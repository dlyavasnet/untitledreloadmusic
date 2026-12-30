use serde_json::Value;
use std::{sync::{OnceLock, Mutex}, time::Duration};

pub type Result<T> = std::result::Result<T, String>;
pub type Response = std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>;

pub fn agent() -> ureq::Agent {
    static AGENT: OnceLock<Mutex<Option<(Option<String>, ureq::Agent)>>> = OnceLock::new();
    let mut cached = AGENT.get_or_init(|| Mutex::new(None)).lock().unwrap();
    let proxy = crate::network::http_proxy();
    if let Some((previous, agent)) = cached.as_ref() {
        if *previous == proxy { return agent.clone(); }
    }
    let mut config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .http_status_as_error(false);
    if let Some(url) = proxy.as_deref() {
        config = config.proxy(Some(ureq::Proxy::new(url).expect("local proxy URL")));
    }
    let agent: ureq::Agent = config.build().into();
    *cached = Some((proxy, agent.clone()));
    agent
}

pub fn json(res: Response, service: &str) -> Result<Value> {
    let mut res = checked(res, service)?;
    res.body_mut().read_json().map_err(|e| format!("{service}: {e}"))
}

pub fn checked(res: Response, service: &str) -> Result<ureq::http::Response<ureq::Body>> {
    let res = res.map_err(|e| format!("{service}: нет связи ({e})"))?;
    match res.status().as_u16() {
        200..=299 => Ok(res),
        401 | 403 => Err(format!("{service}: доступ отклонён, войдите в аккаунт заново")),
        451 => Err(format!("{service}: недоступно из вашего региона (выключите или смените VPN)")),
        code => Err(format!("{service}: ошибка {code}")),
    }
}

pub fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

pub fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
