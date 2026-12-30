//! Spotify's Web Playback SDK runs in a hidden WKWebView in a helper process.
//! The parent owns the account tokens and sends access tokens only over stdin.

use crate::{model::Track, spotify_web_auth};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    process::Stdio,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Sender},
    },
    thread,
    time::{Duration, Instant},
};
use tao::{
    event::Event as WindowEvent,
    event_loop::{ControlFlow, EventLoopBuilder},
    window::WindowBuilder,
};
use wry::{BackgroundThrottlingPolicy, NewWindowResponse, WebViewBuilder, http::Response};
#[cfg(target_os = "macos")]
use {
    tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS},
    wry::{WebViewBuilderExtDarwin, WebViewExtMacOS},
};

#[cfg(target_os = "macos")]
#[path = "spotify_meter.rs"]
mod meter;

const PAGE: &str = "mono-spotify://localhost/";

/// WebView2 serves own protocols as local web pages, so there the same page goes
/// by two names: ours in requests, the web one in navigation and messages.
fn is_page(url: &str) -> bool {
    url == PAGE || cfg!(windows) && url == "https://mono-spotify.localhost/"
}
const HTML: &str = include_str!("spotify_player.html");

#[cfg(not(target_os = "macos"))]
pub fn diagnostic(message: &str) {
    eprintln!("[Untitled Spotify] {message}");
}

#[cfg(not(target_os = "macos"))]
pub fn keep_active() {}

#[cfg(target_os = "macos")]
pub fn diagnostic(message: &str) {
    unsafe extern "C" {
        fn spotify_log_event(message: *const std::ffi::c_char);
    }
    if let Ok(message) = std::ffi::CString::new(message) {
        unsafe { spotify_log_event(message.as_ptr()) };
    }
}

#[cfg(target_os = "macos")]
pub fn keep_active() {
    unsafe extern "C" {
        fn spotify_keep_active();
    }
    unsafe { spotify_keep_active() };
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    State {
        generation: u64,
        position_ms: u32,
        duration_ms: u32,
        paused: bool,
        track: Option<Track>,
    },
    Ended {
        generation: u64,
    },
    Failed {
        generation: Option<u64>,
        message: String,
    },
    Detached { generation: u64 },
    Disconnected { generation: u64, refresh: bool },
    Heartbeat,
    Ready { device_id: String },
    DeviceLost,
    /// Spotify Free plays an advertisement; the requested track follows it.
    Ad { generation: u64, active: bool },
    WebViewStopped,
    #[serde(skip)]
    Closed { reason: String },
    TokenNeeded { request_id: u64, refresh: bool },
}

pub(crate) enum HelperMessage {
    Event(Event),
    Eof,
    Stop,
    Retire,
    Silence(Sender<()>),
}

fn watchdog_remaining(heartbeat: Instant, connection_since: Option<Instant>, now: Instant) -> Result<Duration, &'static str> {
    let remaining = Duration::from_secs(75).saturating_sub(now.saturating_duration_since(heartbeat));
    if remaining.is_zero() {
        return Err("WebKit не отвечает");
    }
    if let Some(since) = connection_since {
        let connecting = Duration::from_secs(45).saturating_sub(now.saturating_duration_since(since));
        if connecting.is_zero() {
            return Err("Spotify не восстановил подключение");
        }
        return Ok(remaining.min(connecting));
    }
    Ok(remaining)
}

pub struct Playback {
    pub id: u64,
    pub(crate) commands: Sender<Value>,
    pub(crate) control: Sender<HelperMessage>,
    pub(crate) retiring: bool,
    pub(crate) finished: Option<mpsc::Receiver<()>>,
}

impl Playback {
    pub(crate) fn next_id() -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    pub fn spawn(emit: impl Fn(u64, Event) + Send + 'static) -> Result<Self, String> {
        let id = Self::next_id();
        let executable = std::env::current_exe().map_err(|e| e.to_string())?;
        #[cfg(test)]
        let executable =
            std::env::var_os("MONO_TEST_BINARY").map_or(executable, std::path::PathBuf::from);
        let helper = executable.parent().and_then(|path| path.parent()).map(|contents| {
            contents.join("Helpers/Spotify Playback.app/Contents/MacOS/spotify-playback")
        });
        let executable = helper.filter(|path| path.is_file()).unwrap_or(executable);
        let mut command = crate::sys::command(executable);
        crate::network::helper_proxy(&mut command);
        let mut child = command.arg("--spotify-web-player")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Spotify: не удалось запустить плеер ({e})"))?;
        let mut stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (commands, pending) = mpsc::channel::<Value>();
        let (control, messages) = mpsc::channel();
        thread::spawn(move || {
            for command in pending {
                if command["type"] == "close" || writeln!(stdin, "{command}").is_err() {
                    break;
                }
            }
        });
        let incoming = control.clone();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Ok(event) = serde_json::from_str::<Event>(&line) {
                    if incoming.send(HelperMessage::Event(event)).is_err() {
                        return;
                    }
                }
            }
            let _ = incoming.send(HelperMessage::Eof);
        });
        let reply = commands.clone();
        thread::spawn(move || {
            let mut heartbeat = Instant::now();
            let mut connection_since = Some(heartbeat);
            let mut retiring = false;
            let reason = loop {
                let remaining = match watchdog_remaining(heartbeat, connection_since, Instant::now()) {
                    Ok(remaining) => remaining,
                    Err(reason) => break reason,
                };
                match messages.recv_timeout(remaining) {
                    Ok(HelperMessage::Event(Event::Heartbeat)) => heartbeat = Instant::now(),
                    Ok(HelperMessage::Event(Event::WebViewStopped)) => break "WebKit остановился",
                    Ok(HelperMessage::Event(Event::TokenNeeded { request_id, refresh })) => {
                        let reply = reply.clone();
                        thread::spawn(move || {
                            let command = match spotify_web_auth::access_token(refresh) {
                                Ok(token) => json!({ "type": "token", "request_id": request_id, "token": token }),
                                Err(message) => json!({ "type": "token", "request_id": request_id, "error": message }),
                            };
                            let _ = reply.send(command);
                        });
                    }
                    Ok(HelperMessage::Event(event)) => {
                        match &event {
                            Event::Ready { .. } => connection_since = None,
                            Event::DeviceLost | Event::Disconnected { .. } => {
                                connection_since.get_or_insert_with(Instant::now);
                            }
                            _ => {}
                        }
                        emit(id, event);
                    }
                    Ok(HelperMessage::Silence(ack)) => { let _ = ack.send(()); }
                    Ok(HelperMessage::Retire) => {
                        retiring = true;
                        break "Плеер заменён";
                    }
                    Ok(HelperMessage::Stop | HelperMessage::Eof) => break "Встроенный плеер отключился",
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break "WebKit не отвечает",
                }
            };
            if retiring {
                let _ = reply.send(json!({ "type": "retire" }));
                let deadline = Instant::now() + Duration::from_secs(2);
                while Instant::now() < deadline {
                    if !matches!(child.try_wait(), Ok(None)) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(50));
                }
            }
            // Reap the old output before giving the parent a chance to replace it.
            let _ = child.kill();
            let _ = child.wait();
            let _ = reply.send(json!({ "type": "close" }));
            diagnostic(reason);
            emit(id, Event::Closed { reason: reason.into() });
        });
        Ok(Self { id, commands, control, retiring: false, finished: None })
    }

    pub fn send(&self, command: Value) -> Result<(), String> {
        self.commands
            .send(command)
            .map_err(|_| "Spotify: встроенный плеер закрылся".into())
    }

    pub fn stop(&self) {
        let _ = self.control.send(HelperMessage::Stop);
    }

    pub fn close(mut self) {
        self.stop();
        if let Some(done) = self.finished.take() {
            let _ = done.recv_timeout(Duration::from_secs(10));
        }
    }

    pub fn retire(mut self) {
        self.retiring = true;
        let _ = self.control.send(HelperMessage::Retire);
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        if !self.retiring {
            self.stop();
        }
    }
}

enum WindowMessage {
    PageReady,
    Command(Value),
    MeterRequest(u64),
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    MeterReading(u64, f32, f32),
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    WebViewStopped,
    Close,
}

pub fn window() -> Result<(), String> {
    // Keep this helper responsive while its window is hidden.
    keep_active();
    #[allow(unused_mut)]
    let mut events = EventLoopBuilder::<WindowMessage>::with_user_event().build();
    #[cfg(target_os = "macos")]
    {
        events.set_activation_policy(ActivationPolicy::Prohibited);
        events.set_activate_ignoring_other_apps(false);
    }
    let window = WindowBuilder::new()
        .with_visible(false)
        .with_focused(false)
        .with_decorations(false)
        .with_inner_size(tao::dpi::LogicalSize::new(1.0, 1.0))
        .with_position(tao::dpi::LogicalPosition::new(-10000.0, -10000.0))
        .build(&events)
        .map_err(|e| e.to_string())?;
    let ipc_proxy = events.create_proxy();
    let web = crate::network::webview(WebViewBuilder::new())
        // WebView2 slows a hidden page down; the window itself is out of sight anyway.
        .with_visible(cfg!(windows))
        .with_incognito(true)
        .with_background_throttling(BackgroundThrottlingPolicy::Disabled)
        .with_custom_protocol("mono-spotify".into(), |_, request| {
            let valid = is_page(&request.uri().to_string());
            Response::builder()
                .status(if valid { 200 } else { 404 })
                .header("Content-Type", "text/html; charset=utf-8")
                .body(if valid {
                    HTML.replace("__APP_NAME__", crate::APP_NAME).into_bytes().into()
                } else {
                    Vec::new().into()
                })
                .unwrap()
        })
        .with_navigation_handler(|url| {
            is_page(&url) || url.starts_with("https://sdk.scdn.co/embedded/")
        })
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_ipc_handler(move |request| {
            if !is_page(&request.uri().to_string()) {
                return;
            }
            let Ok(value) = serde_json::from_str::<Value>(request.body()) else {
                return;
            };
            if value["type"] == "page_ready" {
                let _ = ipc_proxy.send_event(WindowMessage::PageReady);
            } else if value["type"] == "retired" {
                let _ = ipc_proxy.send_event(WindowMessage::Close);
            } else if value["type"] == "meter" {
                if let Some(revision) = value["revision"].as_u64() {
                    let _ = ipc_proxy.send_event(WindowMessage::MeterRequest(revision));
                }
            } else {
                println!("{value}");
            }
        })
        .with_url(PAGE);
    // Protected playback needs a secure page; these arguments replace wry's own.
    #[cfg(windows)]
    let web = wry::WebViewBuilderExtWindows::with_additional_browser_args(
        wry::WebViewBuilderExtWindows::with_https_scheme(web, true),
        "--autoplay-policy=no-user-gesture-required --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
         --disable-background-timer-throttling --disable-renderer-backgrounding --disable-backgrounding-occluded-windows",
    );
    #[cfg(target_os = "macos")]
    let web = {
        let crash_proxy = events.create_proxy();
        web.with_on_web_content_process_terminate_handler(move || {
            let _ = crash_proxy.send_event(WindowMessage::WebViewStopped);
        })
    };
    let web = web
        .build(&window)
        .map_err(|e| e.to_string())?;

    // Loudness can only be measured on macOS; elsewhere tracks play as they are.
    #[cfg(target_os = "macos")]
    let meter_proxy = events.create_proxy();
    #[cfg(target_os = "macos")]
    let meter = meter::worker(move |revision, energy, peak| {
        let _ = meter_proxy.send_event(WindowMessage::MeterReading(revision, energy, peak));
    });
    let proxy = events.create_proxy();
    thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if let Ok(command) = serde_json::from_str(&line) {
                if proxy.send_event(WindowMessage::Command(command)).is_err() {
                    return;
                }
            }
        }
        let _ = proxy.send_event(WindowMessage::Close);
    });

    let mut buffer = Vec::new();
    let mut ready = false;
    events.run(move |event, _, control| {
        let _keep_window_alive = &window;
        *control = ControlFlow::Wait;
        match event {
            WindowEvent::UserEvent(WindowMessage::PageReady) => {
                ready = true;
                println!("{}", json!({ "type": "heartbeat" }));
                for command in buffer.drain(..) {
                    let _ = web.evaluate_script(&format!("window.receive({command})"));
                }
            }
            WindowEvent::UserEvent(WindowMessage::Command(command)) if ready => {
                let _ = web.evaluate_script(&format!("window.receive({command})"));
            }
            WindowEvent::UserEvent(WindowMessage::Command(command)) => buffer.push(command),
            WindowEvent::UserEvent(WindowMessage::MeterRequest(revision)) => {
                #[cfg(target_os = "macos")]
                if let Some(pid) = meter::audio_pid(&web.webview()) {
                    let _ = meter.send((pid, revision));
                }
                #[cfg(not(target_os = "macos"))]
                let _ = revision;
            }
            WindowEvent::UserEvent(WindowMessage::MeterReading(revision, energy, peak)) => {
                let _ = web.evaluate_script(&format!("window.measureSpotify({revision},{energy},{peak})"));
            }
            WindowEvent::UserEvent(WindowMessage::WebViewStopped) => {
                println!("{}", json!({ "type": "web_view_stopped" }));
                *control = ControlFlow::Exit;
            }
            WindowEvent::UserEvent(WindowMessage::Close) => *control = ControlFlow::Exit,
            _ => {}
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_page_is_trusted() {
        assert!(is_page(PAGE));
        assert_eq!(is_page("https://mono-spotify.localhost/"), cfg!(windows));
        assert!(!is_page("https://mono-spotify.localhost.example/"));
        assert!(!is_page("https://open.spotify.com/"));
    }

    #[test]
    fn responsive_webkit_cannot_hide_a_stalled_spotify_connection() {
        let disconnected = Instant::now();
        let now = disconnected + Duration::from_secs(45);
        assert_eq!(watchdog_remaining(now, Some(disconnected), now), Err("Spotify не восстановил подключение"));
        assert_eq!(watchdog_remaining(now, None, now), Ok(Duration::from_secs(75)));
    }

    #[test]
    #[ignore = "uses the signed-in Spotify account and takes four minutes; set MONO_TEST_BINARY"]
    fn spotify_idle_device_stays_connected() {
        assert!(std::env::var_os("MONO_TEST_BINARY").is_some());
        let (send, receive) = mpsc::channel();
        let helper = Playback::spawn(move |_, event| {
            let _ = send.send(event);
        }).unwrap();
        helper.send(json!({ "type": "warm", "generation": 0, "volume": 0 })).unwrap();
        let started = Instant::now();
        let first = receive.recv_timeout(Duration::from_secs(35)).unwrap();
        assert!(matches!(first, Event::Ready { .. }), "Spotify did not become ready");
        println!("Spotify Connect ready at {:.1}s", started.elapsed().as_secs_f32());
        let deadline = Instant::now() + Duration::from_secs(250);
        loop {
            match receive.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Err(mpsc::RecvTimeoutError::Timeout) => break,
                Ok(Event::DeviceLost | Event::Ready { .. } | Event::Disconnected { .. }) => panic!("Spotify reconnected in idle"),
                Ok(Event::Closed { reason }) => panic!("Spotify helper stopped: {reason}"),
                Ok(Event::Failed { message, .. }) => panic!("Spotify failed: {message}"),
                Ok(Event::State { paused: false, .. }) => panic!("The idle check started playback"),
                Err(mpsc::RecvTimeoutError::Disconnected) => panic!("Spotify helper stopped"),
                _ => {}
            }
        }
    }
}
