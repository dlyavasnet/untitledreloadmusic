//! Discord Rich Presence, ported from the old UNTITLED client: «Слушает» with
//! the cover, a progress bar and a link. Talks to the local Discord app over
//! its IPC socket, on its own thread.

use crate::{keys, sys::{self, Pipe}};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// Discord ignores updates that come too often.
const SPACING: Duration = Duration::from_secs(2);

#[derive(Clone, PartialEq)]
pub struct Presence {
    pub title: String,
    pub artist: String,
    pub art: Option<String>,
    /// Unix seconds the track started and ends at.
    pub start: u64,
    pub end: u64,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Send `Some` to show a track, `None` to clear the status.
pub fn start() -> Sender<Option<Presence>> {
    let (send, updates) = channel();
    thread::spawn(move || run(updates));
    send
}

fn run(updates: Receiver<Option<Presence>>) {
    let mut socket: Option<Pipe> = None;
    let mut wanted: Option<Presence> = None;
    let mut dirty = false;
    let mut sent = Instant::now() - SPACING;
    loop {
        // While something is unsent, wake up to try again.
        let wait = if dirty { SPACING.saturating_sub(sent.elapsed()).max(Duration::from_millis(100)) } else { Duration::from_secs(3600) };
        match updates.recv_timeout(wait) {
            Ok(next) => {
                wanted = next;
                dirty = true;
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
        if !dirty || sent.elapsed() < SPACING {
            continue;
        }
        sent = Instant::now();
        if socket.is_none() {
            // Nothing to clear if we never connected.
            if wanted.is_none() {
                dirty = false;
                continue;
            }
            socket = connect();
        }
        let Some(stream) = socket.as_mut() else {
            // Discord is not running: look again later.
            sent = Instant::now() + Duration::from_secs(13);
            continue;
        };
        let command = json!({
            "cmd": "SET_ACTIVITY",
            "args": { "pid": std::process::id(), "activity": wanted.as_ref().map(activity) },
            "nonce": now().to_string(),
        });
        match write(stream, 1, &command).and_then(|_| read(stream)) {
            Ok((_, reply)) => {
                if reply["evt"] == "ERROR" {
                    eprintln!("Discord: {}", reply["data"]["message"]);
                }
                dirty = false;
            }
            Err(_) => socket = None,
        }
    }
}

/// Discord wants 2 to 128 characters.
fn fit(text: &str) -> String {
    let mut out: String = text.chars().take(128).collect();
    while out.chars().count() < 2 {
        out.push(' ');
    }
    out
}

fn activity(p: &Presence) -> Value {
    let image = p.art.as_deref().filter(|u| u.starts_with("https://") && u.len() <= 256);
    let mut out = json!({
        "type": 2,
        "details": fit(&p.title),
        "state": fit(&p.artist),
        "assets": {
            "large_image": image.unwrap_or("untitled_logo"),
            "small_image": "untitled_logo",
            "small_text": crate::APP_NAME,
        },
        "instance": false,
    });
    if !keys::SITE.is_empty() {
        out["buttons"] = json!([{ "label": crate::APP_NAME, "url": keys::SITE }]);
    }
    if p.end > p.start {
        out["timestamps"] = json!({ "start": p.start, "end": p.end });
    }
    out
}

fn connect() -> Option<Pipe> {
    if keys::DISCORD.is_empty() {
        return None;
    }
    let mut stream = (0..10).find_map(|i| sys::connect(&sys::pipe_path(&format!("discord-ipc-{i}"))).ok())?;
    sys::read_timeout(&mut stream, Duration::from_secs(5)).ok()?;
    write(&mut stream, 0, &json!({ "v": 1, "client_id": keys::DISCORD })).ok()?;
    let (opcode, _) = read(&mut stream).ok()?;
    (opcode == 1).then_some(stream)
}

fn write(stream: &mut Pipe, opcode: u32, body: &Value) -> std::io::Result<()> {
    stream.write_all(&frame(opcode, body))
}

/// Opcode and length, little endian, then JSON.
fn frame(opcode: u32, body: &Value) -> Vec<u8> {
    let json = body.to_string();
    let mut out = Vec::with_capacity(8 + json.len());
    out.extend_from_slice(&opcode.to_le_bytes());
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(json.as_bytes());
    out
}

fn read(stream: &mut Pipe) -> std::io::Result<(u32, Value)> {
    let mut head = [0u8; 8];
    stream.read_exact(&mut head)?;
    let opcode = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
    let length = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
    if length > 1 << 20 {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut body = vec![0; length];
    stream.read_exact(&mut body)?;
    Ok((opcode, serde_json::from_slice(&body).unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_and_activity() {
        let f = frame(1, &json!({"a": 1}));
        assert_eq!(&f[..8], [1, 0, 0, 0, 7, 0, 0, 0]);
        let p = Presence { title: "a".into(), artist: "b".into(), art: None, start: 10, end: 20 };
        let a = activity(&p);
        assert_eq!(a["details"], "a ");
        assert_eq!(a["timestamps"]["end"], 20);
        assert_eq!(a["assets"]["large_image"], "untitled_logo");
    }

    /// Shows a sample track for a moment, prints Discord's answer, clears it.
    #[test]
    #[ignore = "running Discord, changes the status briefly"]
    fn live_activity() {
        let mut stream = connect().expect("Discord");
        let p = Presence {
            title: "Проверка".into(),
            artist: crate::APP_NAME.into(),
            art: Some("https://i1.sndcdn.com/avatars-default-t500x500.jpg".into()),
            start: now(),
            end: now() + 60,
        };
        for activity in [Some(activity(&p)), None] {
            let command = json!({ "cmd": "SET_ACTIVITY", "args": { "pid": std::process::id(), "activity": activity }, "nonce": "1" });
            write(&mut stream, 1, &command).unwrap();
            let (_, reply) = read(&mut stream).unwrap();
            println!("PROBE evt={} error={} name={}", reply["evt"], reply["data"]["message"], reply["data"]["name"]);
        }
    }

    /// Connects to a running Discord without changing the status.
    #[test]
    #[ignore = "running Discord"]
    fn live_handshake() {
        assert!(connect().is_some());
    }
}
