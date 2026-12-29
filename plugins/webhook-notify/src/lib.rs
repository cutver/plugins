//! Cutver plugin that dispatches release lifecycle notifications to Slack,
//! Discord, or generic JSON webhooks.
//!
//! Implements `lifecycle.v1` for `on_post_release`, `on_post_promote`,
//! `on_rollback`, and `on_publish_failed`.

pub mod client;
pub mod config;
pub mod error;
pub mod format;
pub mod types;

use cutver_pdk::{
    Capability, PROTOCOL_VERSION, PluginInvocation, PluginOperation, PostPromotePayload,
    PostReleasePayload, PublishFailedPayload, RollbackPayload,
};
use error::PluginError;
use std::path::Path;
use types::{Notification, NotifyConfig, NotifyResponse};

#[cfg(target_arch = "wasm32")]
use extism_pdk::{FnResult, plugin_fn};

/// Core invocation dispatcher decoupled from Extism host calls and filesystem access.
///
/// # Errors
///
/// Returns [`PluginError`] when the envelope is invalid, the protocol/capability/operation is
/// unsupported, configuration or URL validation fails, serialization fails, or webhook delivery
/// fails.
pub fn invoke_with<C, E, R>(
    input: &str,
    client: &C,
    env_lookup: E,
    read_file: R,
) -> Result<String, PluginError>
where
    C: client::WebhookClient + ?Sized,
    E: Fn(&str) -> Option<String>,
    R: Fn(&Path) -> Result<Vec<u8>, std::io::Error>,
{
    let invocation: PluginInvocation =
        serde_json::from_str(input).map_err(PluginError::Envelope)?;

    if invocation.protocol != PROTOCOL_VERSION {
        return Err(PluginError::UnsupportedProtocol {
            received: invocation.protocol,
            expected: PROTOCOL_VERSION.to_string(),
        });
    }

    if invocation.capability != Capability::LifecycleV1 {
        return Err(PluginError::UnsupportedCapability {
            capability: invocation.capability.as_str().to_string(),
        });
    }

    let response = match invocation.operation {
        PluginOperation::OnPostRelease => {
            let payload: PostReleasePayload =
                decode_payload("on_post_release", invocation.payload)?;
            dispatch(
                &payload.root_dir,
                payload.dry_run,
                |cfg| format::from_post_release(&payload, cfg),
                client,
                &env_lookup,
                &read_file,
            )?
        }
        PluginOperation::OnPostPromote => {
            let payload: PostPromotePayload =
                decode_payload("on_post_promote", invocation.payload)?;
            dispatch(
                &payload.root_dir,
                payload.dry_run,
                |cfg| format::from_post_promote(&payload, cfg),
                client,
                &env_lookup,
                &read_file,
            )?
        }
        PluginOperation::OnRollback => {
            let payload: RollbackPayload = decode_payload("on_rollback", invocation.payload)?;
            dispatch(
                &payload.root_dir,
                payload.dry_run,
                |cfg| format::from_rollback(&payload, cfg),
                client,
                &env_lookup,
                &read_file,
            )?
        }
        PluginOperation::OnPublishFailed => {
            let payload: PublishFailedPayload =
                decode_payload("on_publish_failed", invocation.payload)?;
            dispatch(
                &payload.root_dir,
                payload.dry_run,
                |cfg| format::from_publish_failed(&payload, cfg),
                client,
                &env_lookup,
                &read_file,
            )?
        }
        other => {
            return Err(PluginError::UnsupportedOperation {
                operation: other.as_str().to_string(),
            });
        }
    };

    serde_json::to_string(&response).map_err(PluginError::Response)
}

fn decode_payload<T: serde::de::DeserializeOwned>(
    operation: &str,
    payload: serde_json::Value,
) -> Result<T, PluginError> {
    serde_json::from_value(payload).map_err(|source| PluginError::Payload {
        operation: operation.to_string(),
        source,
    })
}

fn dispatch<C, E, R, B>(
    root_dir: &str,
    dry_run: bool,
    build_notification: B,
    client: &C,
    env_lookup: &E,
    read_file: &R,
) -> Result<NotifyResponse, PluginError>
where
    C: client::WebhookClient + ?Sized,
    E: Fn(&str) -> Option<String>,
    R: Fn(&Path) -> Result<Vec<u8>, std::io::Error>,
    B: FnOnce(&NotifyConfig) -> Notification,
{
    let cfg = config::load_config(root_dir, env_lookup, read_file)?;
    let url = config::resolve_webhook_url(&cfg, env_lookup)?;
    let notification = build_notification(&cfg);
    let body = serde_json::to_string(&format::format_payload(cfg.format, &notification, &cfg))
        .map_err(PluginError::Response)?;

    if dry_run {
        return Ok(NotifyResponse {
            protocol: PROTOCOL_VERSION.to_string(),
            sent: false,
            dry_run: true,
            event: notification.event.to_string(),
            format: cfg.format,
            status_code: None,
        });
    }

    let status_code = client.post_json(&url, &cfg.headers, &body)?;
    Ok(NotifyResponse {
        protocol: PROTOCOL_VERSION.to_string(),
        sent: true,
        dry_run: false,
        event: notification.event.to_string(),
        format: cfg.format,
        status_code: Some(status_code),
    })
}

/// Exported Extism entry point for `wasm32-wasip1`.
#[cfg(target_arch = "wasm32")]
#[plugin_fn]
pub fn invoke(input: String) -> FnResult<String> {
    let client = client::ExtismWebhookClient;
    let env_lookup = |key: &str| -> Option<String> { extism_pdk::config::get(key).ok().flatten() };
    invoke_with(&input, &client, env_lookup, |path| std::fs::read(path)).map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    use client::MockWebhookClient;
    use types::WebhookFormat;

    fn missing_file(_: &Path) -> Result<Vec<u8>, std::io::Error> {
        Err(std::io::Error::new(std::io::ErrorKind::NotFound, "missing"))
    }

    fn hook_env(key: &str) -> Option<String> {
        (key == "CUTVER_WEBHOOK_URL")
            .then(|| "https://hooks.slack.com/services/T1/B1/SECRET".to_string())
    }

    #[test]
    fn rejects_invalid_protocol_capability_and_operation() {
        let mock = MockWebhookClient::with_status(200);

        let bad_protocol = r#"{"protocol":"2","capability":"lifecycle.v1","operation":"on_post_release","payload":{}}"#;
        let err = invoke_with(bad_protocol, &mock, hook_env, missing_file).unwrap_err();
        assert!(matches!(err, PluginError::UnsupportedProtocol { .. }));

        let bad_cap =
            r#"{"protocol":"1","capability":"manifest.v1","operation":"read","payload":{}}"#;
        let err = invoke_with(bad_cap, &mock, hook_env, missing_file).unwrap_err();
        assert!(matches!(err, PluginError::UnsupportedCapability { .. }));

        let bad_op = r#"{"protocol":"1","capability":"lifecycle.v1","operation":"on_pre_bump","payload":{}}"#;
        let err = invoke_with(bad_op, &mock, hook_env, missing_file).unwrap_err();
        assert!(matches!(err, PluginError::UnsupportedOperation { .. }));
    }

    #[test]
    fn dry_run_validates_config_and_skips_http_post() {
        let envelope = r#"{
            "protocol": "1",
            "capability": "lifecycle.v1",
            "operation": "on_post_release",
            "payload": {
                "root_dir": "/workspace",
                "version": "1.3.0",
                "tag_name": "v1.3.0",
                "commit_sha": "4f2c1ab8",
                "dry_run": true,
                "notes": "Release notes"
            }
        }"#;
        let mock = MockWebhookClient::with_status(200);
        let raw = invoke_with(envelope, &mock, hook_env, missing_file).unwrap();
        let resp: NotifyResponse = serde_json::from_str(&raw).unwrap();

        assert_eq!(resp.protocol, "1");
        assert!(!resp.sent);
        assert!(resp.dry_run);
        assert_eq!(resp.event, "on_post_release");
        assert_eq!(resp.format, WebhookFormat::Generic);
        assert_eq!(resp.status_code, None);
        assert!(mock.recorded_requests().is_empty());

        // Missing URL still fails in dry-run mode.
        let err = invoke_with(envelope, &mock, |_| None, missing_file).unwrap_err();
        assert!(matches!(err, PluginError::MissingWebhookUrl { .. }));
    }

    #[test]
    fn dispatches_post_release_with_custom_headers() {
        let toml_text = r#"
[plugins.webhook-notify.config]
format = "slack"
[plugins.webhook-notify.config.headers]
X-Custom-Header = "cutver"
"#;
        let envelope = r###"{
            "protocol": "1",
            "capability": "lifecycle.v1",
            "operation": "on_post_release",
            "payload": {
                "root_dir": "/workspace",
                "version": "1.3.0",
                "tag_name": "v1.3.0",
                "commit_sha": "4f2c1ab8",
                "dry_run": false,
                "notes": "## v1.3.0\n- Shipped"
            }
        }"###;
        let mock = MockWebhookClient::with_status(200);
        let raw = invoke_with(envelope, &mock, hook_env, |_| {
            Ok(toml_text.as_bytes().to_vec())
        })
        .unwrap();
        let resp: NotifyResponse = serde_json::from_str(&raw).unwrap();

        assert_eq!(resp.protocol, "1");
        assert!(resp.sent);
        assert!(!resp.dry_run);
        assert_eq!(resp.event, "on_post_release");
        assert_eq!(resp.format, WebhookFormat::Slack);
        assert_eq!(resp.status_code, Some(200));

        let recorded = mock.recorded_requests();
        assert_eq!(recorded.len(), 1);
        assert_eq!(
            recorded[0]
                .headers
                .get("X-Custom-Header")
                .map(String::as_str),
            Some("cutver")
        );
        let body: serde_json::Value = serde_json::from_str(&recorded[0].body).unwrap();
        assert!(body["blocks"].is_array());
    }

    #[test]
    fn dispatches_golden_post_promote_fixture() {
        let envelope = r#"{"protocol":"1","capability":"lifecycle.v1","operation":"on_post_promote","payload":{"channel":"stable","commit_sha":"4f2c1ab8d9e0f1a2b3c4d5e6f7a8b9c0d1e2f3a4","current_version":"1.3.0-rc.1","dry_run":false,"next_version":"1.3.0","root_dir":"/workspace","tag_name":"v1.3.0"}}"#;
        let mock = MockWebhookClient::with_status(204);
        let raw = invoke_with(envelope, &mock, hook_env, missing_file).unwrap();
        let resp: NotifyResponse = serde_json::from_str(&raw).unwrap();

        assert!(resp.sent);
        assert_eq!(resp.event, "on_post_promote");
        assert_eq!(resp.status_code, Some(204));
        let body: serde_json::Value =
            serde_json::from_str(&mock.recorded_requests()[0].body).unwrap();
        assert_eq!(body["event"], "on_post_promote");
        assert_eq!(body["status"], "info");
        assert_eq!(body["fields"]["Channel"], "stable");
        assert_eq!(body["fields"]["Transition"], "1.3.0-rc.1 -> 1.3.0");
    }

    #[test]
    fn dispatches_golden_rollback_fixture() {
        let envelope = r#"{"protocol":"1","capability":"lifecycle.v1","operation":"on_rollback","payload":{"current_version":"1.2.3","dry_run":false,"error":"post_bump failed","next_version":"1.3.0","root_dir":"/workspace","tag_name":"v1.3.0"}}"#;
        let mock = MockWebhookClient::with_status(200);
        let raw = invoke_with(envelope, &mock, hook_env, missing_file).unwrap();
        let resp: NotifyResponse = serde_json::from_str(&raw).unwrap();

        assert!(resp.sent);
        assert_eq!(resp.event, "on_rollback");
        let body: serde_json::Value =
            serde_json::from_str(&mock.recorded_requests()[0].body).unwrap();
        assert_eq!(body["event"], "on_rollback");
        assert_eq!(body["status"], "warning");
        assert_eq!(body["details"], "post_bump failed");
    }

    #[test]
    fn dispatches_golden_publish_failed_fixture() {
        let envelope = r#"{"protocol":"1","capability":"lifecycle.v1","operation":"on_publish_failed","payload":{"commit_sha":"4f2c1ab8d9e0f1a2b3c4d5e6f7a8b9c0d1e2f3a4","dry_run":false,"error":"exit status 1","resume_command":"cutver release publish --tag v1.3.0 --commit 4f2c1ab8d9e0f1a2b3c4d5e6f7a8b9c0d1e2f3a4 --resume","root_dir":"/workspace","step":"publish_commands","tag_name":"v1.3.0","version":"1.3.0"}}"#;
        let mock = MockWebhookClient::with_status(200);
        let raw = invoke_with(envelope, &mock, hook_env, missing_file).unwrap();
        let resp: NotifyResponse = serde_json::from_str(&raw).unwrap();

        assert!(resp.sent);
        assert_eq!(resp.event, "on_publish_failed");
        let body: serde_json::Value =
            serde_json::from_str(&mock.recorded_requests()[0].body).unwrap();
        assert_eq!(body["event"], "on_publish_failed");
        assert_eq!(body["status"], "error");
        assert_eq!(body["fields"]["Step"], "publish_commands");
        assert!(
            body["details"]
                .as_str()
                .unwrap()
                .contains("cutver release publish --tag v1.3.0")
        );
    }
}
