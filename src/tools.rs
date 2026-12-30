//! Locating command line helpers. Apps started from Finder get a minimal PATH, so
//! Homebrew locations are checked explicitly; on Windows they lie in the `tools`
//! folder beside the player.

use std::path::PathBuf;

fn folders() -> Vec<PathBuf> {
    let mut folders = Vec::new();
    if cfg!(windows) {
        if let Some(own) = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.to_path_buf())) {
            folders.push(own.join("tools"));
            folders.push(own);
        }
    } else {
        folders.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    }
    folders.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()));
    folders
}

pub fn find(name: &str) -> Option<PathBuf> {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    folders().into_iter().map(|d| d.join(&file)).find(|p| p.is_file())
}

/// The program, or what to do about its absence.
pub fn need(name: &str) -> Result<PathBuf, String> {
    find(name).ok_or_else(|| if cfg!(windows) {
        format!("Не найден {name}. Положите {name}.exe в папку tools рядом с плеером")
    } else {
        format!("Не найден {name}. Установите: brew install {name}")
    })
}

pub fn path_env() -> std::ffi::OsString {
    std::env::join_paths(folders()).unwrap_or_else(|_| std::env::var_os("PATH").unwrap_or_default())
}

/// Keep the proxy local to the individual media helper.
pub fn media_command(bin: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    let mut command = crate::sys::command(bin);
    if let Some(proxy) = crate::network::http_proxy() {
        command.env("http_proxy", &proxy).env("https_proxy", &proxy)
            .env("HTTP_PROXY", &proxy).env("HTTPS_PROXY", &proxy);
    }
    command
}
