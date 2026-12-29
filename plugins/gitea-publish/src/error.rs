//! Domain errors for the `gitea-publish` plugin.

use thiserror::Error;

/// Errors that can occur during invocation and execution of `gitea-publish`.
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

    /// The envelope named an operation this plugin does not implement for the capability.
    #[error("unsupported operation `{operation}`")]
    UnsupportedOperation { operation: String },

    /// The payload could not be decoded.
    #[error("invalid payload for operation `{operation}`: {source}")]
    Payload {
        operation: String,
        #[source]
        source: serde_json::Error,
    },

    /// The response could not be encoded.
    #[error("failed to encode response: {0}")]
    Response(#[source] serde_json::Error),

    /// Authentication token is missing.
    #[error(
        "missing authentication token: none of GITEA_TOKEN, FORGEJO_TOKEN, or CODEBERG_TOKEN is configured in plugin environment"
    )]
    MissingToken,

    /// API base URL is missing.
    #[error(
        "missing API base URL: set `api_url` in [plugins.gitea-publish.config] or one of GITEA_API_URL, FORGEJO_API_URL, GITEA_SERVER_URL, FORGEJO_SERVER_URL (for example: https://codeberg.org/api/v1)"
    )]
    MissingApiUrl,

    /// API base URL is malformed or uses an unsupported scheme.
    #[error(
        "invalid API base URL `{url}`: expected an http:// or https:// URL (for example: https://codeberg.org/api/v1)"
    )]
    InvalidApiUrl { url: String },

    /// Repository identifier (`owner/repo`) could not be determined.
    #[error(
        "could not determine repository: specify `repository` in configuration or via GITEA_REPOSITORY, FORGEJO_REPOSITORY, or GITHUB_REPOSITORY"
    )]
    MissingRepository,

    /// Invalid repository format.
    #[error(
        "invalid repository format `{0}`: expected `owner/repo` with two non-empty segments and no `..`"
    )]
    InvalidRepository(String),

    /// Gitea / Forgejo REST API returned an error response.
    #[error("Gitea API error: HTTP {status} from {endpoint}: {message}")]
    GiteaApi {
        status: u16,
        endpoint: String,
        message: String,
    },

    /// No release matched the requested tag.
    #[error("release for tag `{tag}` was not found")]
    ReleaseNotFound { tag: String },

    /// An asset could not be read.
    #[error("failed to read asset at `{path}`: {reason}")]
    AssetRead { path: String, reason: String },

    /// An asset glob matched zero files.
    #[error("asset pattern `{pattern}` matched no files")]
    AssetGlobEmpty { pattern: String },

    /// An asset glob pattern or path is invalid or escapes the workspace.
    #[error("invalid asset pattern `{pattern}`: {reason}")]
    AssetGlobInvalid {
        pattern: String,
        reason: &'static str,
    },

    /// Two distinct matched paths would upload under the same asset name.
    #[error(
        "duplicate release asset filename `{filename}` matched by both `{first}` and `{second}`"
    )]
    DuplicateAssetFilename {
        filename: String,
        first: String,
        second: String,
    },

    /// Uploaded asset SHA-256 digest did not match the requested digest.
    #[error("checksum mismatch for asset `{name}`: expected `{expected}`, computed `{actual}`")]
    ChecksumMismatch {
        name: String,
        expected: String,
        actual: String,
    },

    /// Error making HTTP request.
    #[error("HTTP request to `{url}` failed: {reason}")]
    Http { url: String, reason: String },

    /// The host did not supply the rendered release entry.
    #[error(
        "missing release notes: the host supplied no rendered changelog entry for this release; declare `[changelog] path` in cutver.toml so Cutver can render it"
    )]
    MissingReleaseNotes,

    /// The configuration file exists but could not be read or decoded.
    #[error("failed to read `{path}`: {reason}; fix the file or its permissions before releasing")]
    ConfigUnreadable { path: String, reason: String },

    /// The configuration file is not valid TOML.
    #[error(
        "`{path}` is not valid TOML: {source}; fix the syntax before Cutver reads the configuration"
    )]
    ConfigParse {
        path: String,
        #[source]
        source: toml::de::Error,
    },

    /// A configuration key has the wrong TOML shape.
    #[error(
        "`{key}` in `{path}` must be a table: write `[plugins.gitea-publish.config]` followed by `key = value` lines"
    )]
    ConfigShape { path: String, key: String },

    /// The configuration block is valid TOML but not a valid plugin configuration.
    #[error(
        "`[plugins.gitea-publish.config]` in `{path}` is invalid: {source}; compare each key with the plugin README"
    )]
    ConfigInvalid {
        path: String,
        #[source]
        source: toml::de::Error,
    },

    /// An environment variable override carried an invalid value.
    #[error("invalid environment value for `{key}` (`{value}`): expected {expected}")]
    InvalidEnvValue {
        key: String,
        value: String,
        expected: &'static str,
    },
}
