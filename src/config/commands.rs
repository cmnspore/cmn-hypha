use agent_first_data::document::Value;
use serde_json::json;

use super::files::{ValueKind, kind_of, pointer};
use super::{HyphaConfig, config_path};
use crate::error::{ErrorCode, HyphaError, Result};

/// `hypha config list`
pub fn list() -> Result<serde_json::Value> {
    let (config, unknown_keys) = HyphaConfig::load_with_unknown_keys()?;
    let path = config_path();
    Ok(json!({
        "path": path,
        "exists": path.exists(),
        "config": config,
        "unknown_keys": unknown_keys,
    }))
}

/// `hypha config set KEY VALUE`
pub fn set(key: &str, text: &str) -> Result<serde_json::Value> {
    let value = parse(key, kind_of(key)?, text)?;
    let config = HyphaConfig::update(&[(key, Some(value))]).map_err(|e| {
        if e.code == ErrorCode::ConfigValueInvalid {
            e.context(key)
        } else {
            e
        }
    })?;
    Ok(json!({ "key": key, "value": effective(&config, key)? }))
}

/// `hypha config unset KEY`: go back to the default.
pub fn unset(key: &str) -> Result<serde_json::Value> {
    kind_of(key)?;
    let config = HyphaConfig::update(&[(key, None)])?;
    Ok(json!({ "key": key, "value": effective(&config, key)? }))
}

fn effective(config: &HyphaConfig, key: &str) -> Result<serde_json::Value> {
    Ok(serde_json::to_value(config)?
        .pointer(&pointer(key))
        .cloned()
        .unwrap_or(serde_json::Value::Null))
}

fn parse(key: &str, kind: ValueKind, text: &str) -> Result<Value> {
    let expected =
        |what: &str| HyphaError::new(ErrorCode::ConfigValueInvalid, format!("{key} takes {what}"));
    match kind {
        ValueKind::Text if text.is_empty() => Err(expected("a value").hint(format!(
            "to go back to the default, run: hypha config unset {key}"
        ))),
        ValueKind::Text => Ok(json!(text).into()),
        ValueKind::Count => text
            .parse::<i64>()
            .ok()
            .filter(|count| *count >= 0)
            .map(Value::Integer)
            .ok_or_else(|| expected("a whole number")),
        ValueKind::Flag => text
            .parse()
            .map(Value::Bool)
            .map_err(|_| expected("true or false")),
        ValueKind::TextList => serde_json::from_str::<Vec<String>>(text)
            .map(|items| json!(items).into())
            .map_err(|_| expected("a JSON array of strings, such as [\".git\", \".cmn\"]")),
    }
}
