//! App-local network route. The bundled tpws runs only as a loopback SOCKS
//! listener. The HTTP adapter is for FFmpeg, mpv and clients using CONNECT.
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    process::{Child, Stdio},
    sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}},
    thread,
    time::{Duration, Instant},
};

static ROUTE: Mutex<Option<Route>> = Mutex::new(None);
const HOSTS: &str = "spotify.com,spotifycdn.com,scdn.co,spotifycdn.net,soundcloud.com,sndcdn.com,youtube.com,youtu.be,googlevideo.com,ytimg.com,youtube-nocookie.com,googleapis.com";

struct Route {
    child: Child,
    socks: u16,
    http: u16,
    running: Arc<AtomicBool>,
}

impl Drop for Route {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Release);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(target_os = "macos")]
pub fn helper(args: &[String]) -> i32 {
    use std::ffi::{CString, c_char};
    unsafe extern "C" {
        fn mono_tpws_main(argc: i32, argv: *mut *mut c_char) -> i32;
    }
    let Some(port) = args.first().and_then(|s| s.parse::<u16>().ok()).filter(|p| *p > 1024) else { return 1 };
    let options = [
        "tpws".to_owned(), "--socks".into(), "--bind-addr=127.0.0.1".into(),
        format!("--port={port}"), "--filter-tcp=443".into(),
        format!("--hostlist-domains={HOSTS}"), "--split-pos=1,midsld".into(),
    ];
    let mut strings: Vec<_> = options.into_iter().map(|s| CString::new(s).unwrap().into_bytes_with_nul()).collect();
    let mut argv: Vec<_> = strings.iter_mut().map(|s| s.as_mut_ptr().cast::<c_char>()).collect();
    argv.push(std::ptr::null_mut());
    // EOF on the parent's private pipe also stops the helper after a crash.
    thread::spawn(|| {
        let _ = std::io::stdin().read(&mut [0u8; 1]);
        std::process::exit(0);
    });
    // SAFETY: argv and its mutable, null-terminated buffers live until main returns.
    unsafe { mono_tpws_main(strings.len() as i32, argv.as_mut_ptr()) }
}

pub fn enabled() -> bool { ROUTE.lock().unwrap().is_some() }

pub fn http_proxy() -> Option<String> {
    ROUTE.lock().unwrap().as_ref().map(|route| format!("http://127.0.0.1:{}", route.http))
}

pub fn socks_proxy() -> Option<String> {
    ROUTE.lock().unwrap().as_ref().map(|route| format!("socks5://127.0.0.1:{}", route.socks))
}

pub fn configure(enabled: bool) -> Result<(), String> {
    let mut route = ROUTE.lock().unwrap();
    if enabled == route.is_some() { return Ok(()); }
    if !enabled {
        *route = None;
        return Ok(());
    }
    if !cfg!(target_os = "macos") { return Err("Zapret доступен в версии для macOS".into()); }
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
    let http = listener.local_addr().map_err(|e| e.to_string())?.port();
    let socks = TcpListener::bind(("127.0.0.1", 0)).and_then(|l| l.local_addr()).map_err(|e| e.to_string())?.port();
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let mut child = crate::sys::command(std::env::current_exe().map_err(|e| e.to_string())?)
        .arg("--network-helper").arg(socks.to_string())
        .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null())
        .spawn().map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if child.try_wait().map_err(|e| e.to_string())?.is_some() {
            return Err("Zapret не запустился".into());
        }
        if TcpStream::connect(("127.0.0.1", socks)).is_ok() { break; }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Zapret не открыл локальный порт".into());
        }
        thread::sleep(Duration::from_millis(25));
    }
    let running = Arc::new(AtomicBool::new(true));
    let active = running.clone();
    thread::spawn(move || {
        while active.load(Ordering::Acquire) {
            match listener.accept() {
                Ok((client, _)) => { thread::spawn(move || { let _ = tunnel(client, socks); }); }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(10)),
                Err(_) => break,
            }
        }
    });
    *route = Some(Route { child, socks, http, running });
    Ok(())
}

fn tunnel(mut client: TcpStream, port: u16) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    let invalid = || Error::new(ErrorKind::InvalidData, "Invalid CONNECT request");
    client.set_nonblocking(false)?;
    client.set_read_timeout(Some(Duration::from_secs(8)))?;
    let mut header = Vec::new();
    while !header.ends_with(b"\r\n\r\n") {
        if header.len() >= 8192 { return Err(invalid()); }
        let mut byte = [0];
        client.read_exact(&mut byte)?;
        header.push(byte[0]);
    }
    let line = std::str::from_utf8(&header).map_err(|_| invalid())?.lines().next().ok_or_else(invalid)?;
    let address = line.strip_prefix("CONNECT ").and_then(|s| s.split_whitespace().next()).ok_or_else(invalid)?;
    let (host, target) = address.rsplit_once(':').ok_or_else(invalid)?;
    let target: u16 = target.parse().map_err(|_| invalid())?;
    if host.is_empty() || host.len() > 253 || !host.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'-') {
        return Err(invalid());
    }
    let mut upstream = TcpStream::connect(("127.0.0.1", port))?;
    upstream.set_read_timeout(Some(Duration::from_secs(10)))?;
    upstream.write_all(&[5, 1, 0])?;
    let mut agreement = [0; 2];
    upstream.read_exact(&mut agreement)?;
    if agreement != [5, 0] { return Err(invalid()); }
    let mut request = vec![5, 1, 0, 3, host.len() as u8];
    request.extend_from_slice(host.as_bytes());
    request.extend_from_slice(&target.to_be_bytes());
    upstream.write_all(&request)?;
    let mut reply = [0; 4];
    upstream.read_exact(&mut reply)?;
    if reply[1] != 0 {
        client.write_all(b"HTTP/1.1 502 Bad Gateway\r\n\r\n")?;
        return Err(invalid());
    }
    let len = match reply[3] {
        1 => 4, 4 => 16,
        3 => { let mut len = [0]; upstream.read_exact(&mut len)?; len[0] as usize }
        _ => return Err(invalid()),
    };
    upstream.read_exact(&mut vec![0; len + 2])?;
    client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")?;
    client.set_read_timeout(None)?;
    upstream.set_read_timeout(None)?;
    let mut incoming = client.try_clone()?;
    let mut outgoing = upstream.try_clone()?;
    thread::spawn(move || {
        let _ = std::io::copy(&mut incoming, &mut outgoing);
        let _ = outgoing.shutdown(std::net::Shutdown::Write);
    });
    let _ = std::io::copy(&mut upstream, &mut client);
    client.shutdown(std::net::Shutdown::Both)
}

pub fn webview(builder: wry::WebViewBuilder<'_>) -> wry::WebViewBuilder<'_> {
    let Some(port) = std::env::var("MONO_PROXY_PORT").ok().and_then(|s| s.parse::<u16>().ok()) else { return builder };
    builder.with_proxy_config(wry::ProxyConfig::Http(wry::ProxyEndpoint {
        host: "127.0.0.1".into(), port: port.to_string(),
    }))
}

pub fn helper_proxy(command: &mut std::process::Command) {
    if let Some(route) = ROUTE.lock().unwrap().as_ref() {
        command.env("MONO_PROXY_PORT", route.http.to_string());
    }
}

/// Probe the same HTTP client that the service adapters use. Report the HTTP
/// status separately from a transport failure, without sending account tokens.
pub fn check() -> String {
    let endpoints = [
        ("Spotify", "https://open.spotify.com/"),
        ("SoundCloud", "https://soundcloud.com/"),
        ("YouTube", "https://music.youtube.com/"),
    ];
    let jobs = endpoints.map(|(name, url)| thread::spawn(move || {
        let response = crate::http::agent().head(url).config()
            .timeout_global(Some(Duration::from_secs(8))).build().call();
        match response {
            Ok(response) => format!("{name} · HTTP {}", response.status().as_u16()),
            Err(_) => format!("{name} · {}", crate::i18n::tr("Нет связи")),
        }
    }));
    jobs.into_iter().filter_map(|job| job.join().ok()).collect::<Vec<_>>().join("   ")
}
