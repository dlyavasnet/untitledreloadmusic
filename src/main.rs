#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
mod i18n;
mod anim;
mod app;
mod artist;
mod artist_view;
mod brand;
mod names;
mod network;
mod pages;
mod recs;
mod taste;
mod art;
mod auth;
mod author;
mod download;
mod bar;
mod cache;
mod details;
mod discord;
mod emoji;
mod frame;
mod eq;
mod panel;
mod http;
mod icons;
mod lrclib;
mod keys;
mod likes;
mod menu;
mod model;
mod profile;
mod settings;
mod splash;
mod onboarding;
mod player;
mod plays;
mod sources;
mod soundcloud;
mod spotify;
mod spotify_playback;
mod spotify_browser;
mod spotify_web_auth;
mod store;
mod sys;
mod theme;
mod toast;
mod tools;
mod views;
mod yandex;
mod ytmusic;

use eframe::egui;

pub const APP_NAME: &str = "Untitled Reload";

/// An empty icon tells eframe to leave the bundle icon in the Dock. Windows has
/// no such thing and shows on the taskbar what the window brings.
fn window_icon() -> egui::IconData {
    if cfg!(windows) {
        eframe::icon_data::from_png_bytes(include_bytes!("../bundle/icon.png")).unwrap_or_default()
    } else {
        egui::IconData::default()
    }
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    // WebView2 would otherwise write next to the program. The sign-in window and
    // the Spotify player set it up differently, so they cannot share one folder.
    #[cfg(windows)]
    {
        let folder = if args.get(1).is_some_and(|a| a == "--login") { "webview-login" } else { "webview-spotify" };
        // SAFETY: nothing else runs yet.
        unsafe { std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", store::dir().join(folder)) };
    }
    #[cfg(target_os = "macos")]
    if args.get(1).is_some_and(|a| a == "--network-helper") {
        std::process::exit(network::helper(&args[2..]));
    }
    let saved = store::load_config();
    i18n::start(saved.language, !saved.onboarding_complete);
    if args.get(1).is_some_and(|a| a == "--login") {
        auth::window(args.get(2).map_or("yandex", String::as_str));
    }
    if args.get(1).is_some_and(|a| a == "--spotify-web-player") {
        return match spotify_playback::window() {
            Ok(()) => Ok(()),
            Err(error) => {
                eprintln!("Spotify: {error}");
                std::process::exit(1);
            }
        };
    }
    if args.get(1).is_some_and(|a| a == "--spotify-web-login") {
        match spotify::sign_in() {
            Ok(()) => return Ok(()),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
    }
    let first_setup = args.iter().any(|arg| arg == "--setup")
        || !saved.onboarding_complete;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(APP_NAME)
            .with_icon(window_icon())
            .with_decorations(!frame::OWN)
            .with_inner_size(if first_setup { onboarding::INTRO_SIZE } else { app::SIZE })
            .with_min_inner_size(if first_setup { onboarding::CARD_MIN } else { app::MIN_SIZE })
            // The first-run window is a card with nothing behind it.
            .with_transparent(true)
            .with_fullsize_content_view(true)
            .with_title_shown(false)
            .with_titlebar_shown(false),
        centered: first_setup,
        // The setup card needs a see-through window, which on Windows only OpenGL gives.
        #[cfg(windows)]
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(APP_NAME, options, Box::new(move |cc| {
        #[cfg(windows)]
        frame::install(cc, first_setup);
        Ok(Box::new(app::App::new(cc, first_setup)))
    }))
}
