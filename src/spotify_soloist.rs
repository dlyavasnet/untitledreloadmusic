//! Native Spotify Connect playback via the separately installed official Soloist.
use crate::{
    model::{Source, Track},
    spotify_playback::{Event, HelperMessage, Playback},
};
use serde_json::{Value, json};
use std::{
    fs,
    net::{TcpStream, SocketAddr},
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tungstenite::{Message, WebSocket};

pub fn data_dir() -> PathBuf {
    crate::store::dir().join("soloist")
}

fn executable() -> Option<PathBuf> {
    let binary = data_dir().join("soloist");
    if binary.is_file() { Some(binary) } else { crate::tools::find("soloist") }
}

pub fn available() -> bool {
    executable().is_some()
}

pub fn configured() -> bool {
    available() && data_dir().join("key-configured").is_file()
}

pub fn setup_key(key: &str) -> Result<(), String> {
    use std::io::Write;
    let binary = executable().ok_or("Soloist не установлен")?;
    let dir = data_dir();
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut child = Command::new(binary).arg("setup-api-key")
        .arg("--data-dir").arg(&dir)
        .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null())
        .spawn().map_err(|e| e.to_string())?;
    let result = child.stdin.take().ok_or("Не удалось передать ключ")?
        .write_all(format!("{}\n", key.trim()).as_bytes());
    let status = child.wait().map_err(|e| e.to_string())?;
    result.map_err(|e| e.to_string())?;
    if !status.success() { return Err("Soloist не сохранил ключ".into()); }
    fs::write(dir.join("key-configured"), "").map_err(|e| e.to_string())
}

pub fn spawn(emit: impl Fn(u64, Event) + Send + 'static) -> Result<Playback, String> {
    let binary = executable().ok_or("Spotify: установите Soloist в настройках")?;
    let dir = data_dir();
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let id = Playback::next_id();
    let mut child = Command::new(binary)
        .arg("--data-dir").arg(&dir)
        .args(["--device-name", "Untitled Music Reload", "--ws", "127.0.0.1:0",
            "--volume-normalization", "normal", "--integrator-name", "Untitled-Reload"])
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .spawn().map_err(|e| format!("Spotify Soloist: {e}"))?;
    let (commands, pending) = mpsc::channel();
    let (control, stop) = mpsc::channel();
    thread::spawn(move || {
        let result = (|| {
            let start = Instant::now();
            let socket = loop {
                if stop.try_recv().is_ok() { return Ok(()); }
                if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                    return Err(format!("Soloist завершился ({status}). Проверьте ключ и версию в настройках"));
                }
                if let Some(port) = fs::read_to_string(dir.join("ws.port")).ok().and_then(|v| v.trim().parse::<u16>().ok()) {
                    let address = SocketAddr::from(([127, 0, 0, 1], port));
                    if let Ok(stream) = TcpStream::connect_timeout(&address, Duration::from_millis(200)) {
                        stream.set_read_timeout(Some(Duration::from_secs(2))).map_err(|e| e.to_string())?;
                        stream.set_write_timeout(Some(Duration::from_secs(2))).map_err(|e| e.to_string())?;
                        if let Ok((socket, _)) = tungstenite::client(format!("ws://{address}"), stream) {
                            break socket;
                        }
                    }
                }
                if start.elapsed() > Duration::from_secs(15) { return Err("Soloist не открыл соединение".into()); }
                thread::sleep(Duration::from_millis(100));
            };
            socket.get_ref().set_read_timeout(Some(Duration::from_millis(80))).map_err(|e| e.to_string())?;
            run(socket, pending, stop, |event| emit(id, event))
        })();
        let _ = child.kill();
        let _ = child.wait();
        emit(id, Event::Closed { reason: result.err().unwrap_or_else(|| "Soloist остановлен".into()) });
    });
    Ok(Playback { id, commands, control, retiring: false })
}

fn send(socket: &mut WebSocket<TcpStream>, command: &str, fields: Value) -> Result<(), String> {
    let mut value = json!({"type":"command", "command":command});
    if let Some(fields) = fields.as_object() {
        for (key, field) in fields { value[key] = field.clone(); }
    }
    socket.send(Message::Text(value.to_string().into())).map_err(|e| e.to_string())
}

fn track(item: &Value) -> Option<Track> {
    let uri = item["uri"].as_str()?;
    let id = uri.strip_prefix("spotify:track:")?;
    let meta = &item["decorations"];
    let artist = meta["creators"].as_array().into_iter().flatten()
        .filter_map(|v| v["entity"]["decorations"]["identity"]["name"].as_str())
        .collect::<Vec<_>>().join(", ");
    Some(Track {
        source: Source::Spotify,
        id: id.into(),
        title: meta["identity"]["name"].as_str().unwrap_or("").into(),
        artist,
        duration: meta["playback"]["duration_ms"].as_f64().unwrap_or(0.0) / 1000.0,
        art: meta["visual_identity"]["cover"][0]["url"].as_str().map(str::to_owned),
        url: uri.into(),
    })
}

fn run(
    mut socket: WebSocket<TcpStream>,
    pending: mpsc::Receiver<Value>,
    stop: mpsc::Receiver<HelperMessage>,
    emit: impl Fn(Event),
) -> Result<(), String> {
    let mut generation = 0;
    let mut logged_in = false;
    let mut active = false;
    let mut volume = 70;
    let mut selected: Option<String> = None;
    let mut loading: Option<(String, u64, bool)> = None;
    let mut last_track: Option<String> = None;
    let mut suppressed = true;
    let mut previous_position: u32 = 0;
    let mut previous_duration: u32 = 0;
    let mut last_query = Instant::now();
    loop {
        if stop.try_recv().is_ok() {
            if logged_in && active { let _ = send(&mut socket, "pause", json!({})); }
            return Ok(());
        }
        for command in pending.try_iter() {
            generation = command["generation"].as_u64().unwrap_or(generation);
            match command["type"].as_str() {
                Some("warm" | "volume") => {
                    volume = (command["volume"].as_f64().unwrap_or(0.7) * 100.0).round().clamp(0.0, 100.0) as u32;
                    if logged_in { send(&mut socket, "set_volume", json!({"volume":volume}))?; }
                }
                Some("select" | "stop") => {
                    if let Some((uri, _, _)) = loading.take() { last_track = Some(uri); }
                    selected = None;
                    suppressed = true;
                    if logged_in && active { send(&mut socket, "pause", json!({}))?; }
                }
                Some("load") if logged_in => {
                    let uri = command["uri"].as_str().unwrap_or_default().to_owned();
                    let position = command["position_ms"].as_u64().unwrap_or(0);
                    let paused = command["paused"].as_bool().unwrap_or(false);
                    selected = Some(uri.clone());
                    loading = Some((uri.clone(), position, paused));
                    suppressed = false;
                    send(&mut socket, "set_volume", json!({"volume":volume}))?;
                    send(&mut socket, "play", json!({"uri":uri}))?;
                }
                Some("pause") if logged_in => {
                    let paused = command["paused"].as_bool().unwrap_or(true);
                    if let Some(load) = loading.as_mut() { load.2 = paused; }
                    else { send(&mut socket, if paused {"pause"} else {"play"}, json!({}))?; }
                }
                Some("seek") if logged_in => {
                    let position = command["position_ms"].as_u64().unwrap_or(0);
                    if let Some(load) = loading.as_mut() { load.1 = position; }
                    else { send(&mut socket, "seek", json!({"position_ms":position}))?; }
                }
                _ => {}
            }
        }
        if logged_in && last_query.elapsed() >= Duration::from_millis(350) {
            send(&mut socket, "get_state", json!({}))?;
            last_query = Instant::now();
        }
        let message = match socket.read() {
            Ok(Message::Text(message)) => message,
            Ok(Message::Close(_)) => return Err("Soloist отключился".into()),
            Ok(_) => continue,
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => continue,
            Err(e) => return Err(format!("Soloist: {e}")),
        };
        let Ok(value) = serde_json::from_str::<Value>(&message) else { continue };
        match value["type"].as_str() {
            Some("auth_state") => {
                let ready = value["logged_in"].as_bool().unwrap_or(false);
                active = value["is_active"].as_bool().unwrap_or(false);
                if ready && !logged_in {
                    send(&mut socket, "set_volume", json!({"volume":volume}))?;
                    emit(Event::Ready { device_id: "soloist".into() });
                } else if !ready && logged_in {
                    loading = None;
                    emit(Event::Disconnected { generation, refresh: false });
                }
                logged_in = ready;
            }
            Some("playback_state") if logged_in => {
                let was_active = active;
                active = value["is_active"].as_bool().unwrap_or(false);
                if !active {
                    if was_active && !suppressed && loading.is_none() {
                        emit(Event::Detached { generation });
                    }
                    continue;
                }
                let status = value["status"].as_str().unwrap_or("idle");
                let Some(t) = track(&value["item"]) else { continue };
                if let Some((uri, position, paused)) = loading.as_ref() {
                    if uri != &t.url || status != "playing" { continue; }
                    if *position > 0 { send(&mut socket, "seek", json!({"position_ms":position}))?; }
                    if *paused { send(&mut socket, "pause", json!({}))?; }
                    loading = None;
                    last_track = Some(t.url.clone());
                    previous_position = 0;
                    previous_duration = 0;
                    continue;
                }
                if status == "buffering" || status == "idle" { continue; }
                if suppressed {
                    if status != "playing" { continue; }
                    // Ignore a stale snapshot after our pause command.
                    if last_track.as_ref() == Some(&t.url) { continue; }
                    suppressed = false;
                }
                let duration_ms = (t.duration * 1000.0) as u32;
                let anchor = &value["position"];
                let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
                let delta = now.saturating_sub(anchor["timestamp_ms"].as_u64().unwrap_or(now));
                let position_ms = (anchor["position_ms"].as_f64().unwrap_or(0.0) +
                    delta as f64 * anchor["speed"].as_f64().unwrap_or(0.0)).max(0.0) as u32;
                let changed = last_track.as_ref() != Some(&t.url);
                if changed && selected.is_some() && selected == last_track && previous_duration > 0
                    && previous_position.saturating_add(1500) >= previous_duration {
                    send(&mut socket, "pause", json!({}))?;
                    last_track = Some(t.url);
                    selected = None;
                    suppressed = true;
                    emit(Event::Ended { generation });
                    continue;
                }
                previous_position = position_ms;
                previous_duration = duration_ms;
                let external = changed && selected.as_ref() != Some(&t.url);
                last_track = Some(t.url.clone());
                selected = Some(t.url.clone());
                emit(Event::State { generation, position_ms: position_ms.min(duration_ms), duration_ms,
                    paused: status != "playing", track: external.then_some(t) });
            }
            Some("error") if loading.is_some() => {
                loading = None;
                suppressed = true;
                emit(Event::Failed { generation: Some(generation), message: value["message"].as_str().unwrap_or("Soloist: ошибка воспроизведения").to_owned() });
            }
            _ => {}
        }
    }
}
