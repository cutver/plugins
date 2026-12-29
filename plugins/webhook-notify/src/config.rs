//! Configuration loading, environment overrides, and webhook URL validation/redaction.

use crate::error::PluginError;
use crate::types::{DEFAULT_URL_ENV, NotifyConfig, WebhookFormat};
use std::path::Path;
use std::str::FromStr;

const PLUGIN_KEY: &str = "webhook-notify";
const CONFIG_KEY: &str = "config";
const CONFIG_PREFIX: &str = "plugins.webhook-notify";
const REDACTED_MARKER: &str = "<redacted>";

/// Loads effective configuration from `<root_dir>/cutver.toml` and applies env overrides.
///
/// Missing `cutver.toml` or missing `[plugins.webhook-notify.config]` falls back to defaults.
/// Unreadable files, malformed TOML, wrong table shapes, unknown keys, and invalid env values
/// fail closed.
///
/// # Errors
///
/// Returns [`PluginError`] when configuration cannot be read, parsed, or validated.
pub fn load_config<F, R>(
    root_dir: &str,
    env_lookup: F,
    read_file: R,
) -> Result<NotifyConfig, PluginError>
where
    F: Fn(&str) -> Option<String>,
    R: Fn(&Path) -> Result<Vec<u8>, std::io::Error>,
{
    let path = Path::new(root_dir).join("cutver.toml");
    let mut config = match read_optional_table(&path, &read_file)? {
        Some(table) => {
            table
                .try_into::<NotifyConfig>()
                .map_err(|source| PluginError::ConfigInvalid {
                    path: path.display().to_string(),
                    source,
                })?
        }
        None => NotifyConfig::default(),
    };
    apply_env_overrides(&mut config, &env_lookup)?;
    Ok(config)
}

/// Resolves and validates the outbound webhook URL.
///
/// The environment variable named by `config.url_env` (defaulting to `CUTVER_WEBHOOK_URL`)
/// always takes precedence over `config.url`.
///
/// # Errors
///
/// Returns [`PluginError::MissingWebhookUrl`] when no URL is configured, or
/// [`PluginError::InvalidWebhookUrl`] when the resolved URL lacks a valid `http://` or
/// `https://` scheme and host.
pub fn resolve_webhook_url<F>(config: &NotifyConfig, env_lookup: F) -> Result<String, PluginError>
where
    F: Fn(&str) -> Option<String>,
{
    let env_var = if config.url_env.trim().is_empty() {
        DEFAULT_URL_ENV
    } else {
        config.url_env.trim()
    };

    let candidate = env_lookup(env_var)
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            config
                .url
                .as_deref()
                .filter(|value| !value.trim().is_empty())
                .map(ToOwned::to_owned)
        })
        .ok_or_else(|| PluginError::MissingWebhookUrl {
            env_var: env_var.to_string(),
        })?;

    validate_webhook_url(&candidate)
}

/// Redacts sensitive parts of a webhook URL while preserving `<scheme>://<host[:port]>`.
///
/// Any userinfo, path, query string, or fragment is replaced so webhook secrets cannot leak
/// into error messages or serialized responses. Invalid URLs are replaced with `<redacted>`.
pub fn redact_webhook_url(url: &str) -> String {
    let trimmed = url.trim();
    let Some((scheme, after_scheme)) = split_http_scheme(trimmed) else {
        return REDACTED_MARKER.to_string();
    };

    let authority_end = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let authority = &after_scheme[..authority_end];
    let rest = &after_scheme[authority_end..];
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);

    if validate_host_port(host_port).is_err() {
        return REDACTED_MARKER.to_string();
    }

    if rest.is_empty() {
        format!("{scheme}://{host_port}")
    } else {
        format!("{scheme}://{host_port}/{REDACTED_MARKER}")
    }
}

fn validate_webhook_url(raw_url: &str) -> Result<String, PluginError> {
    let trimmed = raw_url.trim();
    let Some((_, after_scheme)) = split_http_scheme(trimmed) else {
        return Err(PluginError::InvalidWebhookUrl {
            url: redact_webhook_url(trimmed),
            reason: "URL must start with `https://` or `http://`",
        });
    };

    if trimmed.chars().any(char::is_whitespace) || trimmed.chars().any(char::is_control) {
        return Err(PluginError::InvalidWebhookUrl {
            url: redact_webhook_url(trimmed),
            reason: "URL must not contain whitespace or control characters",
        });
    }

    let authority_end = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let authority = &after_scheme[..authority_end];
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);

    validate_host_port(host_port).map_err(|reason| PluginError::InvalidWebhookUrl {
        url: redact_webhook_url(trimmed),
        reason,
    })?;

    Ok(trimmed.to_string())
}

fn split_http_scheme(url: &str) -> Option<(&'static str, &str)> {
    if let Some(rest) = url.strip_prefix("https://") {
        Some(("https", rest))
    } else {
        url.strip_prefix("http://").map(|rest| ("http", rest))
    }
}

fn validate_host_port(host_port: &str) -> Result<(), &'static str> {
    if host_port.is_empty() {
        return Err("URL must include a non-empty host");
    }

    if let Some(after_open) = host_port.strip_prefix('[') {
        let Some((ipv6_host, tail)) = after_open.split_once(']') else {
            return Err("IPv6 host is missing closing `]`");
        };
        if ipv6_host.is_empty() {
            return Err("URL must include a non-empty host");
        }
        if tail.is_empty() {
            return Ok(());
        }
        let Some(port) = tail.strip_prefix(':') else {
            return Err("invalid characters after IPv6 host");
        };
        return validate_port(port);
    }

    if let Some((host, port)) = host_port.rsplit_once(':') {
        if host.is_empty() {
            return Err("URL must include a non-empty host");
        }
        if host.contains(':') {
            return Err("IPv6 host must be enclosed in brackets");
        }
        return validate_port(port);
    }

    Ok(())
}

fn validate_port(port: &str) -> Result<(), &'static str> {
    if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
        return Err("URL port must be a valid number");
    }
    port.parse::<u16>()
        .map(|_| ())
        .map_err(|_| "URL port must be between 0 and 65535")
}

fn read_optional_table<R>(path: &Path, read_file: &R) -> Result<Option<toml::Table>, PluginError>
where
    R: Fn(&Path) -> Result<Vec<u8>, std::io::Error>,
{
    let Some(content) = read_optional_text(path, read_file)? else {
        return Ok(None);
    };
    let document: toml::Table = content.parse().map_err(|source| PluginError::ConfigParse {
        path: path.display().to_string(),
        source,
    })?;

    let Some(plugins) = table_entry(&document, "", "plugins", path)? else {
        return Ok(None);
    };
    let Some(plugin) = table_entry(plugins, "plugins", PLUGIN_KEY, path)? else {
        return Ok(None);
    };
    let Some(config) = table_entry(plugin, CONFIG_PREFIX, CONFIG_KEY, path)? else {
        return Ok(None);
    };

    Ok(Some(config.clone()))
}

fn table_entry<'a>(
    parent: &'a toml::Table,
    prefix: &str,
    key: &str,
    path: &Path,
) -> Result<Option<&'a toml::Table>, PluginError> {
    let Some(value) = parent.get(key) else {
        return Ok(None);
    };
    let Some(table) = value.as_table() else {
        return Err(PluginError::ConfigShape {
            path: path.display().to_string(),
            key: join_key(prefix, key),
        });
    };
    Ok(Some(table))
}

fn join_key(prefix: &str, key: &str) -> String {
    if prefix.is_empty() {
        return key.to_string();
    }
    format!("{prefix}.{key}")
}

fn read_optional_text<R>(path: &Path, read_file: &R) -> Result<Option<String>, PluginError>
where
    R: Fn(&Path) -> Result<Vec<u8>, std::io::Error>,
{
    let bytes = match read_file(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(PluginError::ConfigUnreadable {
                path: path.display().to_string(),
                reason: error.to_string(),
            });
        }
    };

    String::from_utf8(bytes)
        .map(Some)
        .map_err(|error| PluginError::ConfigUnreadable {
            path: path.display().to_string(),
            reason: format!("the file is not valid UTF-8 ({error})"),
        })
}

fn apply_env_overrides<F>(config: &mut NotifyConfig, env_lookup: &F) -> Result<(), PluginError>
where
    F: Fn(&str) -> Option<String>,
{
    if let Some(raw_format) = env_lookup("WEBHOOK_NOTIFY_FORMAT") {
        let trimmed = raw_format.trim();
        if !trimmed.is_empty() {
            config.format = WebhookFormat::from_str(trimmed).map_err(|expected| {
                PluginError::InvalidEnvValue {
                    key: "WEBHOOK_NOTIFY_FORMAT".to_string(),
                    value: trimmed.to_string(),
                    expected,
                }
            })?;
        }
    }

    if let Some(prefix) = env_lookup("WEBHOOK_NOTIFY_TITLE_PREFIX") {
        let trimmed = prefix.trim();
        if !trimmed.is_empty() {
            config.title_prefix = Some(trimmed.to_string());
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn missing_file(_: &Path) -> Result<Vec<u8>, std::io::Error> {
        Err(std::io::Error::new(std::io::ErrorKind::NotFound, "missing"))
    }

    #[test]
    fn missing_config_file_uses_defaults() {
        let cfg = load_config("/workspace", |_| None, missing_file).unwrap();
        assert_eq!(cfg, NotifyConfig::default());
        assert_eq!(cfg.format, WebhookFormat::Generic);
        assert_eq!(cfg.url_env, "CUTVER_WEBHOOK_URL");
        assert!(cfg.include_notes);
        assert_eq!(cfg.max_notes_chars, 1500);
    }

    #[test]
    fn rejects_unknown_config_key() {
        let toml_text = r#"
[plugins.webhook-notify.config]
format = "slack"
unknown_key = true
"#;
        let err = load_config(
            "/workspace",
            |_| None,
            |_| Ok(toml_text.as_bytes().to_vec()),
        )
        .unwrap_err();
        assert!(matches!(err, PluginError::ConfigInvalid { .. }));
        assert!(err.to_string().contains("unknown_key"));
    }

    #[test]
    fn rejects_malformed_toml_and_wrong_shape() {
        let err = load_config(
            "/workspace",
            |_| None,
            |_| Ok(b"[plugins.webhook-notify.config\nbroken".to_vec()),
        )
        .unwrap_err();
        assert!(matches!(err, PluginError::ConfigParse { .. }));

        let err = load_config(
            "/workspace",
            |_| None,
            |_| Ok(b"[plugins.webhook-notify]\nconfig = \"not-a-table\"\n".to_vec()),
        )
        .unwrap_err();
        assert!(matches!(
            err,
            PluginError::ConfigShape { ref key, .. } if key == "plugins.webhook-notify.config"
        ));
    }

    #[test]
    fn applies_env_overrides_and_rejects_invalid_format() {
        let toml_text = r#"
[plugins.webhook-notify.config]
format = "generic"
title_prefix = "[old]"
"#;
        let cfg = load_config(
            "/workspace",
            |key| match key {
                "WEBHOOK_NOTIFY_FORMAT" => Some("discord".to_string()),
                "WEBHOOK_NOTIFY_TITLE_PREFIX" => Some("[prod]".to_string()),
                _ => None,
            },
            |_| Ok(toml_text.as_bytes().to_vec()),
        )
        .unwrap();
        assert_eq!(cfg.format, WebhookFormat::Discord);
        assert_eq!(cfg.title_prefix.as_deref(), Some("[prod]"));

        let err = load_config(
            "/workspace",
            |key| match key {
                "WEBHOOK_NOTIFY_FORMAT" => Some("teams".to_string()),
                _ => None,
            },
            missing_file,
        )
        .unwrap_err();
        assert!(matches!(err, PluginError::InvalidEnvValue { .. }));
    }

    #[test]
    fn missing_url_fails_closed_and_env_overrides_config_url() {
        let cfg = NotifyConfig {
            url_env: "CUSTOM_HOOK".to_string(),
            url: None,
            ..NotifyConfig::default()
        };
        let err = resolve_webhook_url(&cfg, |_| None).unwrap_err();
        assert!(matches!(
            err,
            PluginError::MissingWebhookUrl { ref env_var } if env_var == "CUSTOM_HOOK"
        ));

        let with_fallback = NotifyConfig {
            url: Some("https://example.com/fallback".to_string()),
            ..cfg
        };
        assert_eq!(
            resolve_webhook_url(&with_fallback, |_| None).unwrap(),
            "https://example.com/fallback"
        );
        assert_eq!(
            resolve_webhook_url(&with_fallback, |key| {
                (key == "CUSTOM_HOOK")
                    .then(|| "https://hooks.slack.com/services/T1/B1/ENV".to_string())
            })
            .unwrap(),
            "https://hooks.slack.com/services/T1/B1/ENV"
        );
        assert_eq!(
            resolve_webhook_url(&with_fallback, |key| {
                (key == "CUSTOM_HOOK").then(|| "   ".to_string())
            })
            .unwrap(),
            "https://example.com/fallback"
        );
    }

    #[test]
    fn redacts_webhook_urls_and_never_leaks_secrets_in_errors() {
        assert_eq!(
            redact_webhook_url("https://hooks.slack.com/services/T000/B000/SUPERSECRET"),
            "https://hooks.slack.com/<redacted>"
        );
        assert_eq!(
            redact_webhook_url("https://discord.com/api/webhooks/123456/TOP_SECRET_TOKEN"),
            "https://discord.com/<redacted>"
        );
        assert_eq!(
            redact_webhook_url("http://localhost:8080/hook?token=secret#frag"),
            "http://localhost:8080/<redacted>"
        );
        assert_eq!(
            redact_webhook_url("https://user:pass@example.com:8443/path?a=b"),
            "https://example.com:8443/<redacted>"
        );
        assert_eq!(
            redact_webhook_url("https://example.com:8443"),
            "https://example.com:8443"
        );
        assert_eq!(
            redact_webhook_url("ftp://example.com/secret_token"),
            "<redacted>"
        );
        assert_eq!(redact_webhook_url("not-a-url-secret"), "<redacted>");
        assert_eq!(redact_webhook_url("https:///secret_path"), "<redacted>");

        let cfg = NotifyConfig {
            url: Some("ftp://hooks.example.com/MY_RAW_SECRET".to_string()),
            ..NotifyConfig::default()
        };
        let err = resolve_webhook_url(&cfg, |_| None).unwrap_err();
        assert!(matches!(err, PluginError::InvalidWebhookUrl { .. }));
        assert!(!err.to_string().contains("MY_RAW_SECRET"));

        let bad_port_cfg = NotifyConfig {
            url: Some("https://hooks.example.com:99999/MY_RAW_SECRET".to_string()),
            ..NotifyConfig::default()
        };
        let err = resolve_webhook_url(&bad_port_cfg, |_| None).unwrap_err();
        assert!(matches!(err, PluginError::InvalidWebhookUrl { .. }));
        assert!(!err.to_string().contains("MY_RAW_SECRET"));
    }
}
