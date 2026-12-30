fn main() {
    keys();
    let system = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if system == "macos" {
        println!("cargo:rerun-if-changed=vendor/zapret-tpws");
        let root = std::path::Path::new("vendor/zapret-tpws");
        let mut tpws = cc::Build::new();
        tpws.include(root.join("epoll-shim/include"))
            .include(root.join("macos"))
            .define("main", "mono_tpws_main")
            .flag("-std=gnu99")
            .flag("-Wno-address-of-packed-member")
            .warnings(false);
        for folder in [root.to_path_buf(), root.join("epoll-shim/src")] {
            for item in std::fs::read_dir(folder).unwrap() {
                let path = item.unwrap().path();
                if path.extension().is_some_and(|ext| ext == "c") {
                    tpws.file(path);
                }
            }
        }
        tpws.compile("mono_tpws");
        println!("cargo:rustc-link-lib=z");
        println!("cargo:rerun-if-changed=src/spotify_meter.m");
        println!("cargo:rerun-if-changed=src/emoji.m");
        cc::Build::new()
            .file("src/spotify_meter.m")
            .file("src/emoji.m")
            .flag("-fobjc-arc")
            .flag("-mmacosx-version-min=10.15")
            .compile("spotify_meter");
        println!("cargo:rustc-link-lib=framework=CoreAudio");
        println!("cargo:rustc-link-lib=framework=Foundation");
        println!("cargo:rustc-link-lib=framework=CoreText");
        println!("cargo:rustc-link-lib=framework=CoreGraphics");
    }
    if system == "windows" {
        println!("cargo:rerun-if-changed=bundle/windows/untitled.ico");
        winresource::WindowsResource::new()
            .set_icon("bundle/windows/untitled.ico")
            .set("ProductName", "Untitled Reload")
            .set("FileDescription", "Untitled Reload")
            .set("LegalCopyright", "")
            .set_manifest(include_str!("bundle/windows/app.manifest"))
            .compile()
            .expect("Windows resources");
    }
}

/// Hands the ids from `keys.env` (or the environment) over to `src/keys.rs`.
fn keys() {
    println!("cargo:rerun-if-changed=keys.env");
    let file = std::fs::read_to_string("keys.env").unwrap_or_default();
    for name in ["SPOTIFY_CLIENT_ID", "DISCORD_CLIENT_ID", "YANDEX_CLIENT_ID", "YANDEX_LINK_SALT", "SITE_URL", "SOUNDCLOUD_CLIENT_ID", "SOUNDCLOUD_CLIENT_SECRET"] {
        println!("cargo:rerun-if-env-changed=MONO_{name}");
        let saved = file.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix('='));
        let value = std::env::var(format!("MONO_{name}")).ok().or(saved.map(str::to_string)).unwrap_or_default();
        println!("cargo:rustc-env=MONO_{name}={}", value.trim());
    }
}
