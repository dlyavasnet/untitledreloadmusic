//! Sign-in window for services without a desktop OAuth flow. It runs as a
//! separate process (`mono --login <service>`) and prints the token to the
//! parent through a pipe. The password is typed on the service's own page.

use crate::{http::Result, model::Source};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    window::WindowBuilder,
};
use wry::{NewWindowResponse, WebViewBuilder};

/// WebView2 presents itself as Edge, which is what it is.
#[cfg(not(windows))]
const AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15";

/// Called from the app; blocks until the window is closed or signed in.
pub fn request_token(source: Source) -> Result<String> {
    let service = match source {
        Source::Yandex => "yandex",
        _ => return Err("Для этого сервиса окно входа не нужно".into()),
    };
    crate::keys::need(crate::keys::YANDEX)?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut command = crate::sys::command(exe);
    crate::network::helper_proxy(&mut command);
    let out = command.args(["--login", service])
        .output()
        .map_err(|e| e.to_string())?;
    let token = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if token.is_empty() { Err("Вход отменён".into()) } else { Ok(token) }
}

fn token_in(url: &str) -> Option<String> {
    let rest = url.split_once("#access_token=")?.1;
    let token = rest.split('&').next()?;
    (!token.is_empty()).then(|| token.to_string())
}

fn finish(token: &str) -> ! {
    println!("{token}");
    std::process::exit(0)
}

/// Entry point of the helper process.
pub fn oauth_window(url: &str) -> Result<Option<std::process::Child>> {
    if !crate::network::enabled() {
        crate::sys::open(url).map_err(|e| e.to_string())?;
        return Ok(None);
    }
    use std::io::Write;
    let mut command = crate::sys::command(std::env::current_exe().map_err(|e| e.to_string())?);
    crate::network::helper_proxy(&mut command);
    let mut child = command.args(["--login", "oauth"])
        .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null())
        .spawn().map_err(|e| e.to_string())?;
    child.stdin.take().unwrap().write_all(url.as_bytes()).map_err(|e| e.to_string())?;
    Ok(Some(child))
}

pub fn window(service: &str) -> ! {
    let oauth = service == "oauth";
    let url = if oauth {
        use std::io::Read;
        let mut url = String::new();
        if std::io::stdin().read_to_string(&mut url).is_err() || !url.starts_with("https://") {
            std::process::exit(1);
        }
        url
    } else {
        format!("https://oauth.yandex.ru/authorize?response_type=token&client_id={}", crate::keys::YANDEX)
    };
    let event_loop = EventLoopBuilder::<String>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let window = WindowBuilder::new()
        .with_title(if oauth { crate::APP_NAME } else { crate::i18n::tr("Вход в Яндекс") })
        .with_inner_size(LogicalSize::new(520.0, 720.0));
    #[cfg(windows)]
    let window = titlebar::bare(window);
    let window = window
        .build(&event_loop)
        .expect("login window");
    #[cfg(windows)]
    let _titlebar = titlebar::attach(&window, event_loop.create_proxy());
    let page = crate::network::webview(WebViewBuilder::new());
    #[cfg(not(windows))]
    let page = page.with_user_agent(AGENT);
    let page = page
        .with_url(&url)
        // "Continue with Google / Apple" opens a pop-up that must keep its opener.
        .with_new_window_req_handler(|_, _| NewWindowResponse::Allow)
        .with_navigation_handler(move |url| {
            // Only the Yandex redirect carries a token in its address.
            if !oauth && url.starts_with("https://music.yandex.") {
                if let Some(token) = token_in(&url) {
                    let _ = proxy.send_event(token);
                }
            }
            true
        });
    #[cfg(windows)]
    let _webview = page.with_bounds(titlebar::below()).build_as_child(&window).expect("web view");
    #[cfg(not(windows))]
    let _webview = page.build(&window).expect("web view");
    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
            #[cfg(windows)]
            Event::UserEvent(message) if message == titlebar::DRAG => {
                let _ = window.drag_window();
            }
            #[cfg(windows)]
            Event::UserEvent(message) if message == titlebar::CLOSE => *flow = ControlFlow::Exit,
            Event::UserEvent(token) => finish(&token),
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => *flow = ControlFlow::Exit,
            _ => {}
        }
    })
}

/// The player's own title bar over the sign-in page.
#[cfg(windows)]
mod titlebar {
    use tao::{event_loop::EventLoopProxy, platform::windows::WindowBuilderExtWindows, window::{Icon, Window, WindowBuilder}};
    use wry::{Rect, WebView, WebViewBuilder, dpi::{LogicalPosition, LogicalSize}};

    // Not valid in a token, so never taken for one.
    pub const DRAG: &str = "<drag>";
    pub const CLOSE: &str = "<close>";
    const HEIGHT: f64 = 36.0;
    const HTML: &str = r#"<!doctype html><meta charset=utf-8><style>
        html,body{margin:0;height:100%;overflow:hidden;background:#0c0c0c;color:#8a8a8a;user-select:none;cursor:default}
        body{display:flex;align-items:center;font:11px "Segoe UI",sans-serif;border-bottom:1px solid #262626;box-sizing:border-box}
        span{flex:1;padding-left:14px;line-height:35px}
        b{width:46px;height:35px;display:grid;place-items:center}
        b:hover{background:#fff;color:#000}
        </style><span>__TITLE__</span><b><svg width=11 height=11 stroke=currentColor><path d="M.5.5l10 10M10.5.5l-10 10"/></svg></b><script>
        document.oncontextmenu = () => false;
        document.querySelector("span").onmousedown = e => e.button || window.ipc.postMessage("<drag>");
        document.querySelector("b").onclick = () => window.ipc.postMessage("<close>");
        </script>"#;

    fn area(top: f64, height: f64) -> Rect {
        Rect { position: LogicalPosition::new(0.0, top).into(), size: LogicalSize::new(520.0, height).into() }
    }

    pub fn below() -> Rect {
        area(HEIGHT, 720.0 - HEIGHT)
    }

    pub fn bare(window: WindowBuilder) -> WindowBuilder {
        let icon = image::load_from_memory(include_bytes!("../bundle/icon.png")).ok().and_then(|picture| {
            let picture = picture.thumbnail(64, 64).to_rgba8();
            let (width, height) = picture.dimensions();
            Icon::from_rgba(picture.into_raw(), width, height).ok()
        });
        window.with_decorations(false).with_resizable(false).with_undecorated_shadow(true).with_window_icon(icon)
    }

    pub fn attach(window: &Window, proxy: EventLoopProxy<String>) -> Option<WebView> {
        WebViewBuilder::new()
            .with_html(HTML.replace("__TITLE__", crate::i18n::tr("Вход в Яндекс")))
            .with_bounds(area(0.0, HEIGHT))
            .with_ipc_handler(move |request| {
                if [DRAG, CLOSE].contains(&request.body().as_str()) {
                    let _ = proxy.send_event(request.body().clone());
                }
            })
            .build_as_child(window)
            .ok()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn token_from_redirect() {
        let url = "https://music.yandex.ru/#access_token=abc123&token_type=bearer";
        assert_eq!(super::token_in(url).unwrap(), "abc123");
        assert!(super::token_in("https://passport.yandex.ru/auth").is_none());
    }
}
