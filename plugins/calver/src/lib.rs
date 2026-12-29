//! Cutver `versioning.v1` plugin for SemVer-compatible calendar versioning (CalVer).
//!
//! Computes `YYYY.M.MICRO` (default) or `YY.M.MICRO` without leading zeros so
//! every emitted version remains valid SemVer 2.0.

pub mod calver;

use calver::CalVerFormat;
use cutver_pdk::{
    Capability, PROTOCOL_VERSION, PluginInvocation, PluginOperation, VersioningComputeRequest,
    VersioningComputeResponse,
};
#[cfg(target_arch = "wasm32")]
use extism_pdk::{FnResult, plugin_fn};
use thiserror::Error;

/// Errors surfaced while handling a `calver` invocation.
#[derive(Debug, Error)]
pub enum PluginError {
    #[error("invalid invocation envelope: {0}")]
    Envelope(#[source] serde_json::Error),
    #[error("unsupported protocol `{received}`: expected `{expected}`")]
    UnsupportedProtocol { received: String, expected: String },
    #[error("unsupported capability `{capability}`")]
    UnsupportedCapability { capability: String },
    #[error("unsupported operation `{operation}`")]
    UnsupportedOperation { operation: String },
    #[error("invalid payload for operation `{operation}`: {source}")]
    Payload {
        operation: String,
        #[source]
        source: serde_json::Error,
    },
    #[error("failed to encode response: {0}")]
    Response(#[source] serde_json::Error),
    #[error("invalid configuration for `{key}` (`{value}`): expected {expected}")]
    InvalidConfig {
        key: &'static str,
        value: String,
        expected: &'static str,
    },
    #[error("invalid CALVER_DATE: {0}")]
    InvalidDate(String),
    #[error("invalid current version `{0}`: expected SemVer major.minor.patch")]
    InvalidVersion(String),
    #[error("refusing downgrade from `{current}` to `{target}` (clock is behind current version)")]
    ClockSkew { current: String, target: String },
}

/// Target-independent invocation entrypoint for host unit and integration tests.
pub fn invoke_with<E, N>(input: &str, env_lookup: E, now_ymd: N) -> Result<String, PluginError>
where
    E: Fn(&str) -> Option<String>,
    N: FnOnce() -> (i32, u32, u32),
{
    let invocation: PluginInvocation =
        serde_json::from_str(input).map_err(PluginError::Envelope)?;

    if invocation.protocol != PROTOCOL_VERSION {
        return Err(PluginError::UnsupportedProtocol {
            received: invocation.protocol,
            expected: PROTOCOL_VERSION.to_string(),
        });
    }

    if invocation.capability != Capability::VersioningV1 {
        return Err(PluginError::UnsupportedCapability {
            capability: invocation.capability.as_str().to_string(),
        });
    }

    if invocation.operation != PluginOperation::Compute {
        return Err(PluginError::UnsupportedOperation {
            operation: invocation.operation.as_str().to_string(),
        });
    }

    let req: VersioningComputeRequest =
        serde_json::from_value(invocation.payload).map_err(|source| PluginError::Payload {
            operation: "compute".to_string(),
            source,
        })?;

    let format = CalVerFormat::parse(env_lookup("CALVER_FORMAT").as_deref())?;
    let ymd = match env_lookup("CALVER_DATE") {
        Some(raw) if !raw.trim().is_empty() => calver::parse_ymd(&raw)?,
        _ => now_ymd(),
    };

    let (next_version, rationale) = calver::compute_next(&req.current_version, ymd, format)?;
    encode_protocol_response(&VersioningComputeResponse {
        next_version,
        rationale: Some(rationale),
    })
}

fn encode_protocol_response<T: serde::Serialize>(value: &T) -> Result<String, PluginError> {
    let mut encoded = serde_json::to_value(value).map_err(PluginError::Response)?;
    if let Some(map) = encoded.as_object_mut() {
        map.insert(
            "protocol".to_string(),
            serde_json::Value::String(PROTOCOL_VERSION.to_string()),
        );
    }
    serde_json::to_string(&encoded).map_err(PluginError::Response)
}

/// Exported Extism entrypoint for `wasm32-wasip1`.
#[cfg(target_arch = "wasm32")]
#[plugin_fn]
pub fn invoke(input: String) -> FnResult<String> {
    let env_lookup = |key: &str| extism_pdk::config::get(key).ok().flatten();
    let now_ymd = || {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        calver::unix_secs_to_ymd(secs)
    };
    invoke_with(&input, env_lookup, now_ymd).map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(current_version: &str) -> String {
        serde_json::json!({
            "protocol": "1",
            "capability": "versioning.v1",
            "operation": "compute",
            "payload": {
                "root_dir": ".",
                "current_version": current_version,
                "bump_level": "auto",
                "tag_prefix": "v",
                "commits": ["feat: something"]
            }
        })
        .to_string()
    }

    #[test]
    fn same_month_increments_and_new_month_or_year_resets() {
        let out = invoke_with(&req("2026.12.3"), |_| None, || (2026, 12, 29)).unwrap();
        let val: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(val["protocol"], "1");
        assert_eq!(val["next_version"], "2026.12.4");

        let next_month = invoke_with(&req("2026.11.9"), |_| None, || (2026, 12, 1)).unwrap();
        let nm: serde_json::Value = serde_json::from_str(&next_month).unwrap();
        assert_eq!(nm["next_version"], "2026.12.0");

        let next_year = invoke_with(&req("2026.12.4"), |_| None, || (2027, 1, 1)).unwrap();
        let ny: serde_json::Value = serde_json::from_str(&next_year).unwrap();
        assert_eq!(ny["next_version"], "2027.1.0");
    }

    #[test]
    fn supports_short_year_format_date_override_and_prerelease_base() {
        let out = invoke_with(
            &req("26.12.0-beta.1+build.4"),
            |k| match k {
                "CALVER_FORMAT" => Some("YY.M.MICRO".to_string()),
                "CALVER_DATE" => Some("2026-12-29".to_string()),
                _ => None,
            },
            || (2020, 1, 1),
        )
        .unwrap();
        let val: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(val["next_version"], "26.12.1");
    }

    #[test]
    fn refuses_clock_skew_and_invalid_inputs() {
        assert!(matches!(
            invoke_with(&req("2027.1.0"), |_| None, || (2026, 12, 29)).unwrap_err(),
            PluginError::ClockSkew { .. }
        ));
        assert!(matches!(
            invoke_with(
                &req("2026.12.0"),
                |k| (k == "CALVER_DATE").then(|| "bad-date".to_string()),
                || (2026, 12, 29),
            )
            .unwrap_err(),
            PluginError::InvalidDate(_)
        ));
        assert!(matches!(
            invoke_with(
                &req("2026.12.0"),
                |k| (k == "CALVER_FORMAT").then(|| "NOPE".to_string()),
                || (2026, 12, 29),
            )
            .unwrap_err(),
            PluginError::InvalidConfig { .. }
        ));
    }

    #[test]
    fn civil_from_days_handles_epoch_and_leap_years() {
        assert_eq!(calver::civil_from_days(0), (1970, 1, 1));
        assert_eq!(calver::civil_from_days(10_957), (2000, 1, 1));
        assert_eq!(calver::civil_from_days(11_016), (2000, 2, 29));
        assert_eq!(calver::civil_from_days(19_782), (2024, 2, 29));
        assert_eq!(calver::unix_secs_to_ymd(1_767_225_600), (2026, 1, 1));
    }
}
