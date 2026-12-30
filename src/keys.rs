//! Identifiers of the apps registered with the services. They come from
//! `keys.env` when the player is built and are never written in the code; an
//! empty one switches its feature off.

pub const SPOTIFY: &str = env!("MONO_SPOTIFY_CLIENT_ID");
pub const DISCORD: &str = env!("MONO_DISCORD_CLIENT_ID");
pub const YANDEX: &str = env!("MONO_YANDEX_CLIENT_ID");
pub const YANDEX_SALT: &str = env!("MONO_YANDEX_LINK_SALT");
pub const SITE: &str = env!("MONO_SITE_URL");
pub const SOUNDCLOUD: &str = env!("MONO_SOUNDCLOUD_CLIENT_ID");
pub const SOUNDCLOUD_SECRET: &str = env!("MONO_SOUNDCLOUD_CLIENT_SECRET");

pub fn need(key: &'static str) -> Result<&'static str, String> {
    if key.is_empty() { Err("В этой сборке нет ключа сервиса (файл keys.env)".into()) } else { Ok(key) }
}
