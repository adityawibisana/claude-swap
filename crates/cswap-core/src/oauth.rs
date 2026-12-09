//! Anthropic's OAuth endpoints, as Claude Code and the Python tool call them:
//! the token refresh, the usage endpoint and the profile endpoint.
//!
//! A refresh token works once. Once a refresh is posted, its successor must be
//! saved whatever else fails, so [`refresh`] returns the new credential and the
//! caller writes it before doing anything else. The request gets the same 30 s
//! Claude Code gives it: giving up early loses the successor while the server
//! retires the old token.

use crate::cred;
use serde::Serialize;
use serde_json::{json, Value};
use std::time::Duration;

pub const TOKEN_URL: &str = "https://platform.claude.com/v1/oauth/token";
pub const CLIENT_ID: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
pub const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
pub const PROFILE_URL: &str = "https://api.anthropic.com/api/oauth/profile";
pub const BETA: &str = "oauth-2025-04-20";
const USER_AGENT: &str = concat!("claude-swap-desktop/", env!("CARGO_PKG_VERSION"));

fn agent(timeout: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(5))
        .timeout(timeout)
        .user_agent(USER_AGENT)
        .build()
}

#[derive(Debug, PartialEq)]
pub enum Refresh {
    /// The new credential JSON. Persist it before anything else.
    Fresh(String),
    /// Network trouble or a server error: try again later.
    Transient,
    /// The server refused the refresh token (an RFC 6749 error code).
    Dead(String),
    NoRefreshToken,
}

pub fn refresh(credential: &str) -> Refresh {
    let Ok(mut data) = serde_json::from_str::<Value>(credential) else {
        return Refresh::Transient;
    };
    let Some(refresh_token) = data
        .get("claudeAiOauth")
        .and_then(|o| o.get("refreshToken"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
    else {
        return Refresh::NoRefreshToken;
    };
    let response = agent(Duration::from_secs(30))
        .post(TOKEN_URL)
        .set("Content-Type", "application/json")
        .send_json(json!({
            "grant_type": "refresh_token",
            "refresh_token": refresh_token,
            "client_id": CLIENT_ID,
        }));
    let body: Value = match response {
        Ok(resp) => match resp.into_json() {
            Ok(v) => v,
            Err(_) => return Refresh::Transient,
        },
        Err(ureq::Error::Status(code, resp)) => {
            let code_text = resp
                .into_json::<Value>()
                .ok()
                .and_then(|b| b.get("error").and_then(Value::as_str).map(str::to_owned));
            return match code_text {
                Some(c) if (400..500).contains(&code) && (c == "invalid_grant" || c == "invalid_client") => {
                    Refresh::Dead(c)
                }
                _ => Refresh::Transient,
            };
        }
        Err(_) => return Refresh::Transient,
    };
    apply_refresh(&mut data, &body)
}

/// Merge a token-endpoint reply into the credential.
pub fn apply_refresh(data: &mut Value, body: &Value) -> Refresh {
    let (Some(access), Some(expires_in)) = (
        body.get("access_token").and_then(Value::as_str),
        body.get("expires_in").and_then(Value::as_i64),
    ) else {
        return Refresh::Transient;
    };
    let Some(o) = data.get_mut("claudeAiOauth").and_then(Value::as_object_mut) else {
        return Refresh::Transient;
    };
    o.insert("accessToken".into(), json!(access));
    o.insert("expiresAt".into(), json!(cred::now_ms() + expires_in * 1000));
    if let Some(next) = body.get("refresh_token").and_then(Value::as_str) {
        o.insert("refreshToken".into(), json!(next));
    }
    Refresh::Fresh(data.to_string())
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Window {
    pub key: String,
    pub label: String,
    pub utilization: Option<f64>,
    pub resets_at: Option<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq, Default)]
pub struct UsageReading {
    pub windows: Vec<Window>,
}

impl UsageReading {
    pub fn get(&self, key: &str) -> Option<&Window> {
        self.windows.iter().find(|w| w.key == key)
    }

    /// The highest utilisation of any window, the number auto-switch watches.
    pub fn peak(&self) -> f64 {
        self.windows.iter().filter_map(|w| w.utilization).fold(0.0, f64::max)
    }
}

#[derive(Debug, PartialEq)]
pub enum UsageError {
    Unauthorized,
    RateLimited(Option<u64>),
    Http(u16),
    Network,
    BadResponse,
}

impl UsageError {
    pub fn describe(&self) -> String {
        match self {
            UsageError::Unauthorized => "sign-in not accepted".into(),
            UsageError::RateLimited(_) => "usage check rate-limited, retrying later".into(),
            UsageError::Http(c) => format!("usage check failed (HTTP {c})"),
            UsageError::Network => "offline or no answer".into(),
            UsageError::BadResponse => "unexpected answer from the usage endpoint".into(),
        }
    }
}

pub fn fetch_usage(access_token: &str) -> Result<UsageReading, UsageError> {
    let response = agent(Duration::from_secs(8))
        .get(USAGE_URL)
        .set("Authorization", &format!("Bearer {access_token}"))
        .set("anthropic-beta", BETA)
        .call();
    match response {
        Ok(resp) => {
            let body: Value = resp.into_json().map_err(|_| UsageError::BadResponse)?;
            parse_usage(&body).ok_or(UsageError::BadResponse)
        }
        Err(ureq::Error::Status(401, _)) => Err(UsageError::Unauthorized),
        Err(ureq::Error::Status(429, resp)) => Err(UsageError::RateLimited(
            resp.header("retry-after").and_then(|v| v.trim().parse().ok()),
        )),
        Err(ureq::Error::Status(code, _)) => Err(UsageError::Http(code)),
        Err(_) => Err(UsageError::Network),
    }
}

fn model_label(key: &str) -> String {
    let rest = key.trim_start_matches("seven_day_");
    let mut chars = rest.chars();
    match chars.next() {
        Some(f) => format!("{}{} 7d", f.to_uppercase(), chars.as_str()),
        None => "7d".into(),
    }
}

/// Turn the usage endpoint's JSON into windows. `None` when it has none of
/// the shapes this app knows.
pub fn parse_usage(body: &Value) -> Option<UsageReading> {
    let obj = body.as_object()?;
    let mut windows = Vec::new();
    let window = |key: &str, label: String, v: &Value| -> Option<Window> {
        let o = v.as_object()?;
        Some(Window {
            key: key.to_string(),
            label,
            utilization: o.get("utilization").and_then(Value::as_f64),
            resets_at: o.get("resets_at").and_then(Value::as_str).map(str::to_owned),
        })
    };
    for (key, label) in [("five_hour", "5h"), ("seven_day", "7d")] {
        if let Some(w) = obj.get(key).and_then(|v| window(key, label.into(), v)) {
            windows.push(w);
        }
    }
    for (key, v) in obj {
        if key.starts_with("seven_day_") && key != "seven_day_overage_included" {
            if let Some(w) = window(key, model_label(key), v).filter(|w| w.utilization.is_some()) {
                windows.push(w);
            }
        }
    }
    if let Some(limits) = obj.get("limits").and_then(Value::as_array) {
        for lim in limits {
            let name = lim
                .pointer("/scope/model/display_name")
                .and_then(Value::as_str);
            let pct = lim.get("percent").and_then(Value::as_f64);
            if let (Some(name), Some(pct)) = (name, pct) {
                let key = format!("model:{}", name.to_lowercase());
                if windows.iter().any(|w| w.key == key) {
                    continue;
                }
                windows.push(Window {
                    key,
                    label: format!("{name} 7d"),
                    utilization: Some(pct),
                    resets_at: lim.get("resets_at").and_then(Value::as_str).map(str::to_owned),
                });
            }
        }
    }
    if windows.is_empty() && !obj.contains_key("five_hour") && !obj.contains_key("seven_day") {
        return None;
    }
    Some(UsageReading { windows })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub uuid: String,
    pub email: Option<String>,
    pub organization_uuid: Option<String>,
}

/// Whose token is this? `None` on any failure: the answer is advisory.
/// Never call it while holding a lock.
pub fn fetch_profile(access_token: &str) -> Option<Profile> {
    let body: Value = agent(Duration::from_secs(5))
        .get(PROFILE_URL)
        .set("Authorization", &format!("Bearer {access_token}"))
        .set("Content-Type", "application/json")
        .call()
        .ok()?
        .into_json()
        .ok()?;
    parse_profile(&body)
}

pub fn parse_profile(body: &Value) -> Option<Profile> {
    let account = body.get("account")?;
    let uuid = account.get("uuid")?.as_str()?.trim();
    if uuid.is_empty() {
        return None;
    }
    Some(Profile {
        uuid: uuid.to_string(),
        email: account.get("email").and_then(Value::as_str).map(str::to_owned),
        organization_uuid: body
            .pointer("/organization/uuid")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_usage_shapes() {
        let body = json!({
            "five_hour": {"utilization": 72.0, "resets_at": "2026-12-09T12:00:00+00:00"},
            "seven_day": {"utilization": 41, "resets_at": null},
            "seven_day_opus": null,
            "seven_day_sonnet": {"utilization": 10.0},
            "limits": [{"scope": {"model": {"display_name": "Fable"}}, "percent": 15}]
        });
        let r = parse_usage(&body).unwrap();
        assert_eq!(r.get("five_hour").unwrap().utilization, Some(72.0));
        assert_eq!(r.get("seven_day").unwrap().resets_at, None);
        assert_eq!(r.get("seven_day_sonnet").unwrap().label, "Sonnet 7d");
        assert_eq!(r.get("model:fable").unwrap().label, "Fable 7d");
        assert_eq!(r.peak(), 72.0);
        assert!(parse_usage(&json!({"nothing": 1})).is_none());
    }

    #[test]
    fn refresh_reply_keeps_other_fields_and_rotates() {
        let mut data = json!({"claudeAiOauth": {"accessToken": "old", "refreshToken": "r1", "scopes": ["a"]}, "other": 1});
        let out = apply_refresh(&mut data, &json!({"access_token": "new", "expires_in": 3600, "refresh_token": "r2"}));
        let Refresh::Fresh(text) = out else { panic!("expected a fresh credential") };
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["claudeAiOauth"]["accessToken"], "new");
        assert_eq!(v["claudeAiOauth"]["refreshToken"], "r2");
        assert_eq!(v["claudeAiOauth"]["scopes"][0], "a");
        assert_eq!(v["other"], 1);
        assert!(v["claudeAiOauth"]["expiresAt"].as_i64().unwrap() > cred::now_ms());
        assert_eq!(apply_refresh(&mut data, &json!({"error": "x"})), Refresh::Transient);
    }

    #[test]
    fn refresh_without_token_does_not_call_out() {
        assert_eq!(refresh(r#"{"claudeAiOauth":{"accessToken":"a"}}"#), Refresh::NoRefreshToken);
    }

    #[test]
    fn profile_needs_uuid() {
        assert!(parse_profile(&json!({"account": {"email": "a@x"}})).is_none());
        let p = parse_profile(&json!({"account": {"uuid": "u", "email": "a@x"}, "organization": {"uuid": "o"}})).unwrap();
        assert_eq!(p.email.as_deref(), Some("a@x"));
        assert_eq!(p.organization_uuid.as_deref(), Some("o"));
    }
}
