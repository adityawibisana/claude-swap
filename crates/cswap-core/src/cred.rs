//! Reading the parts of a Claude Code credential the app needs. The credential
//! is JSON with a `claudeAiOauth` object; everything else in it is kept as it
//! is. Nothing here ever logs or returns a token in a message.

use serde_json::Value;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OAuth {
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    /// Milliseconds since the Unix epoch.
    pub expires_at: Option<i64>,
    pub subscription_type: Option<String>,
    pub rate_limit_tier: Option<String>,
    pub scopes: Vec<String>,
}

pub fn parse(credential: &str) -> Option<OAuth> {
    let data: Value = serde_json::from_str(credential).ok()?;
    let o = data.get("claudeAiOauth")?.as_object()?;
    let s = |k: &str| o.get(k).and_then(Value::as_str).map(str::to_owned);
    Some(OAuth {
        access_token: s("accessToken"),
        refresh_token: s("refreshToken"),
        expires_at: o.get("expiresAt").and_then(Value::as_f64).map(|v| v as i64),
        subscription_type: s("subscriptionType"),
        rate_limit_tier: s("rateLimitTier"),
        scopes: o
            .get("scopes")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
            .unwrap_or_default(),
    })
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Expired, or within five minutes of it (Claude Code's own buffer).
pub fn is_expired(oauth: &OAuth) -> bool {
    match oauth.expires_at {
        Some(at) => at - 5 * 60 * 1000 <= now_ms(),
        None => false,
    }
}

/// A setup token (`claude setup-token`) can run inference but not read usage.
pub fn is_inference_only(oauth: &OAuth) -> bool {
    !oauth.scopes.is_empty() && oauth.scopes.iter().all(|s| s == "user:inference")
}

/// The plan as people know it: "Max 20x", "Max 5x", "Pro", "Team"...
pub fn plan_label(oauth: &OAuth) -> Option<String> {
    let tier = oauth.rate_limit_tier.as_deref().unwrap_or("");
    if tier.contains("max_20x") {
        return Some("Max 20x".into());
    }
    if tier.contains("max_5x") {
        return Some("Max 5x".into());
    }
    let sub = oauth.subscription_type.as_deref()?;
    let mut chars = sub.chars();
    let first = chars.next()?.to_uppercase().collect::<String>();
    Some(first + chars.as_str())
}

/// A tag for logs: the first 12 hex digits of the token's SHA-256.
pub fn token_tag(token: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(token.as_bytes()))[..12].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_labels() {
        let c = r#"{"claudeAiOauth":{"accessToken":"a","refreshToken":"r","expiresAt":1,"subscriptionType":"max","rateLimitTier":"default_claude_max_20x","scopes":["user:inference","user:profile"]}}"#;
        let o = parse(c).unwrap();
        assert_eq!(o.refresh_token.as_deref(), Some("r"));
        assert!(is_expired(&o));
        assert!(!is_inference_only(&o));
        assert_eq!(plan_label(&o).as_deref(), Some("Max 20x"));
        let pro = parse(r#"{"claudeAiOauth":{"subscriptionType":"pro"}}"#).unwrap();
        assert_eq!(plan_label(&pro).as_deref(), Some("Pro"));
        assert!(parse("not json").is_none());
    }
}
