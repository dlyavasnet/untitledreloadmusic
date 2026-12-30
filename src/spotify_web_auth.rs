use crate::{http, store};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    sync::Mutex,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};
use url::Url;

const REDIRECT: &str = "http://127.0.0.1:8898/login";
const REFRESH_FILE: &str = "spotify-web-refresh.json";
const SCOPES: &str = "streaming user-read-email user-read-private user-modify-playback-state user-library-read user-library-modify playlist-read-private playlist-read-collaborative";
const SIGN_IN: &str = "Spotify: войдите в аккаунт в настройках";

#[derive(Deserialize)]
struct Grant {
    access_token: String,
    expires_in: u64,
    refresh_token: Option<String>,
    scope: Option<String>,
}

static ACCESS: Mutex<Option<(Instant, String)>> = Mutex::new(None);
static REFRESH_NEXT_ACCESS: AtomicBool = AtomicBool::new(false);

pub fn refresh_next_access() {
    REFRESH_NEXT_ACCESS.store(true, Ordering::Release);
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum SavedGrant {
    Scoped { refresh: String, scope: String },
    Legacy(String),
}

impl Default for SavedGrant {
    fn default() -> Self {
        Self::Legacy(String::new())
    }
}

impl SavedGrant {
    fn into_parts(self) -> (String, String) {
        match self {
            Self::Scoped { refresh, scope } => (refresh, scope),
            Self::Legacy(refresh) => (refresh, String::new()),
        }
    }
}

pub fn signed_in() -> bool {
    !store::load_json::<SavedGrant>(REFRESH_FILE).into_parts().0.is_empty()
}

pub fn library_connected() -> bool {
    let (refresh, scope) = store::load_json::<SavedGrant>(REFRESH_FILE).into_parts();
    !refresh.is_empty() && ["user-library-read", "user-library-modify"].into_iter()
        .all(|wanted| scope.split_whitespace().any(|granted| granted == wanted))
}

pub fn sign_out() {
    let mut access = ACCESS.lock().unwrap();
    *access = None;
    let _ = store::save_json(REFRESH_FILE, &"");
}

pub fn access_token(refresh: bool) -> http::Result<String> {
    let mut access = ACCESS.lock().unwrap();
    let refresh = REFRESH_NEXT_ACCESS.swap(false, Ordering::AcqRel) || refresh;
    if let Some((expires, token)) = access.as_ref() {
        if !refresh && *expires > Instant::now() {
            return Ok(token.clone());
        }
    }
    let (refresh, scope) = store::load_json::<SavedGrant>(REFRESH_FILE).into_parts();
    if refresh.is_empty() {
        return Err(SIGN_IN.into());
    }
    let grant = exchange(&[("grant_type", "refresh_token"), ("refresh_token", &refresh)]).inspect_err(|_| {
        *access = None;
    })?;
    remember(grant, refresh, scope, &mut access)
}

pub fn account_id() -> http::Result<String> {
    let token = access_token(false)?;
    let response = http::agent().get("https://api.spotify.com/v1/me")
        .header("Authorization", format!("Bearer {token}")).call();
    http::json(response, "Spotify")?["id"].as_str().filter(|id| !id.is_empty())
        .map(str::to_owned).ok_or_else(|| "Spotify: профиль не содержит идентификатор аккаунта".into())
}

pub fn authorize() -> http::Result<()> {
    let client = crate::keys::need(crate::keys::SPOTIFY)?;
    let (verifier, challenge) = pkce()?;
    let state = random()?;
    let mut url = Url::parse("https://accounts.spotify.com/authorize").unwrap();
    url.query_pairs_mut().extend_pairs([
        ("client_id", client),
        ("redirect_uri", REDIRECT),
        ("response_type", "code"),
        ("scope", SCOPES),
        ("state", &state),
        ("code_challenge_method", "S256"),
        ("code_challenge", &challenge),
    ]);
    let listener = TcpListener::bind("127.0.0.1:8898")
        .map_err(|e| format!("Spotify: не удалось открыть порт входа ({e})"))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let mut window = None;
    let browser = if crate::spotify_browser::available() {
        Some(crate::spotify_browser::begin_authorization(Some(url.as_str()))?)
    } else {
        window = crate::auth::oauth_window(url.as_str())?;
        None
    };
    let code = callback(listener, &state);
    if let Some(child) = window.as_mut() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let code = code?;

    let grant = exchange(&[
        ("grant_type", "authorization_code"),
        ("code", &code),
        ("redirect_uri", REDIRECT),
        ("code_verifier", &verifier),
    ])?;
    if grant.refresh_token.is_none() {
        return Err("Spotify: не вернул токен для повторного входа".into());
    }
    remember(grant, String::new(), SCOPES.into(), &mut ACCESS.lock().unwrap())?;
    if let Some(browser) = browser {
        // The OAuth grant remains valid even when the browser session needs recovery.
        if let Err(message) = browser.finish(false) {
            crate::spotify_playback::diagnostic(&message);
        }
    }
    Ok(())
}

/// A secret for one sign-in, and its fingerprint for the address of the page.
pub(crate) fn pkce() -> http::Result<(String, String)> {
    let verifier = random()?;
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    Ok((verifier, challenge))
}

pub(crate) fn random() -> http::Result<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn callback(listener: TcpListener, state: &str) -> http::Result<String> {
    let deadline = Instant::now() + Duration::from_secs(180);
    while Instant::now() < deadline {
        let (mut stream, _) = match listener.accept() {
            Ok(connection) => connection,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(100));
                continue;
            }
            Err(e) => return Err(e.to_string()),
        };
        // An accepted connection inherits the listener's mode.
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let line = BufReader::new(&stream).lines().next().and_then(Result::ok);
        let result = line.as_deref().and_then(|line| callback_code(line, state));
        let (status, page) = match &result {
            Some(Ok(_)) => ("200 OK", trf!("Вернитесь в {}.", crate::APP_NAME)),
            Some(Err(_)) => ("200 OK", crate::i18n::tr("Авторизация Spotify отменена.").into()),
            None => ("404 Not Found", crate::i18n::tr("Страница не найдена.").into()),
        };
        let _ = write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
            page.len()
        );
        if let Some(result) = result {
            return result;
        }
    }
    Err("Spotify: время на вход вышло".into())
}

fn callback_code(request: &str, state: &str) -> Option<http::Result<String>> {
    let mut words = request.split_whitespace();
    if words.next()? != "GET" {
        return None;
    }
    let url = Url::parse(REDIRECT).ok()?.join(words.next()?).ok()?;
    if url.as_str().split('?').next() != Some(REDIRECT)
        || url.query_pairs().find(|(key, _)| key == "state")?.1 != state
    {
        return None;
    }
    Some(
        url.query_pairs()
            .find(|(key, _)| key == "code")
            .map(|(_, code)| code.into_owned())
            .ok_or_else(|| "Spotify: вход отменён".into()),
    )
}

fn exchange(form: &[(&str, &str)]) -> http::Result<Grant> {
    let response = http::agent()
        .post("https://accounts.spotify.com/api/token")
        .send_form(form.iter().copied().chain([("client_id", crate::keys::SPOTIFY)]));
    let json = http::json(response, "Вход в Spotify")?;
    serde_json::from_value(json).map_err(|_| "Spotify: неверный ответ при входе".into())
}

fn remember(grant: Grant, refresh: String, scope: String, access: &mut Option<(Instant, String)>) -> http::Result<String> {
    if grant.refresh_token.is_some() || grant.scope.as_ref().is_some_and(|new| *new != scope) {
        let saved = SavedGrant::Scoped {
            refresh: grant.refresh_token.unwrap_or(refresh),
            scope: grant.scope.unwrap_or(scope),
        };
        store::save_json(REFRESH_FILE, &saved).map_err(|e| format!("Spotify: не удалось сохранить вход ({e})"))?;
    }
    *access = Some((
        Instant::now() + Duration::from_secs(grant.expires_in.saturating_sub(60)),
        grant.access_token.clone(),
    ));
    Ok(grant.access_token)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_playback_grants_keep_their_refresh_token() {
        let legacy: SavedGrant = serde_json::from_str("\"old-grant\"").unwrap();
        assert_eq!(legacy.into_parts(), ("old-grant".into(), String::new()));
        let saved = SavedGrant::Scoped { refresh: "new-grant".into(), scope: SCOPES.into() };
        let round_trip: SavedGrant = serde_json::from_value(serde_json::to_value(saved).unwrap()).unwrap();
        assert_eq!(round_trip.into_parts(), ("new-grant".into(), SCOPES.into()));
    }

    #[test]
    fn only_accepts_the_registered_callback_and_matching_state() {
        assert_eq!(
            callback_code("GET /login?state=ok&code=a%2Bb HTTP/1.1", "ok"),
            Some(Ok("a+b".into()))
        );
        assert!(callback_code("GET /login?state=other&code=abc HTTP/1.1", "ok").is_none());
        assert!(callback_code("GET /other?state=ok&code=abc HTTP/1.1", "ok").is_none());
    }
}
