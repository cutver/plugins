//! Domain errors for the `webhook-notify` plugin.

use thiserror::Error;

/// Errors returned during invocation, configuration, formatting, and webhook delivery.
#[derive(Debug, Error)]
pub enum PluginError {
    /// The input was not a valid `PluginInvocation` envelope.
    #[error("invalid invocation envelope: {0}")]
    Envelope(#[source] serde_json::Error),

    /// The host sent a wire protocol version this plugin does not implement.
    #[error("unsupported protocol `{received}`: expected `{expected}`")]
    UnsupportedProtocol { received: String, expected: String },

    /// The envelope named a capability this plugin does not implement.
    #[error("unsupported capability `{capability}`")]
    UnsupportedCapability { capability: String },

    /// The envelope named an operation this plugin does not implement.
    #[error("unsupported operation `{operation}`")]
    UnsupportedOperation { operation: String },

    /// The event payload could not be decoded.
    #[error("invalid payload for operation `{operation}`: {source}")]
    Payload {
        operation: String,
        #[source]
        source: serde_json::Error,
    },

    /// The outbound payload or response could not be encoded as JSON.
    #[error("failed to encode JSON: {0}")]
    Response(#[source] serde_json::Error),

    /// The configuration file exists but could not be read or decoded as UTF-8.
    #[error("failed to read `{path}`: {reason}")]
    ConfigUnreadable { path: String, reason: String },

    /// The configuration file is not valid TOML.
    #[error("`{path}` is not valid TOML: {source}")]
    ConfigParse {
        path: String,
        #[source]
        source: toml::de::Error,
    },

    /// A configuration table path has an unexpected TOML type.
    #[error("`{key}` in `{path}` must be a table")]
    ConfigShape { path: String, key: String },

    /// The plugin configuration table failed schema validation.
    #[error("`[plugins.webhook-notify.config]` in `{path}` is invalid: {source}")]
    ConfigInvalid {
        path: String,
        #[source]
        source: toml::de::Error,
    },

    /// An environment variable override contained an invalid value.
    #[error("invalid environment value for `{key}` (`{value}`): expected {expected}")]
    InvalidEnvValue {
        key: String,
        value: String,
        expected: &'static str,
    },

    /// Neither the configured environment variable nor `config.url` supplied a URL.
    #[error("missing webhook URL: set `{env_var}` or configure `url` in cutver.toml")]
    MissingWebhookUrl { env_var: String },

    /// The resolved webhook URL failed scheme or host validation.
    #[error("invalid webhook URL `{url}`: {reason}")]
    InvalidWebhookUrl { url: String, reason: &'static str },

    /// The webhook endpoint returned a non-2xx HTTP status code.
    #[error("webhook HTTP {status} from `{target}`: {message}")]
    WebhookHttp {
        status: u16,
        target: String,
        message: String,
    },

    /// The HTTP transport failed before receiving a valid response.
    #[error("HTTP request to `{target}` failed: {reason}")]
    Http { target: String, reason: String },
}
