//! Data types for the `webhook-notify` plugin.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

/// Default environment variable holding the webhook endpoint URL.
pub const DEFAULT_URL_ENV: &str = "CUTVER_WEBHOOK_URL";

/// Default value for including release notes or error details.
pub const DEFAULT_INCLUDE_NOTES: bool = true;

/// Default character limit for truncated notes and details.
pub const DEFAULT_MAX_NOTES_CHARS: usize = 1500;

/// Supported outbound webhook payload formats.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WebhookFormat {
    /// Slack incoming webhook payload using Block Kit blocks.
    Slack,
    /// Discord webhook payload using embeds.
    Discord,
    /// Provider-agnostic structured JSON payload.
    #[default]
    Generic,
}

impl WebhookFormat {
    /// Returns the canonical lowercase wire representation.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Slack => "slack",
            Self::Discord => "discord",
            Self::Generic => "generic",
        }
    }
}

impl fmt::Display for WebhookFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for WebhookFormat {
    type Err = &'static str;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "slack" => Ok(Self::Slack),
            "discord" => Ok(Self::Discord),
            "generic" => Ok(Self::Generic),
            _ => Err("one of `slack`, `discord`, or `generic`"),
        }
    }
}

fn default_url_env() -> String {
    DEFAULT_URL_ENV.to_string()
}

const fn default_include_notes() -> bool {
    DEFAULT_INCLUDE_NOTES
}

const fn default_max_notes_chars() -> usize {
    DEFAULT_MAX_NOTES_CHARS
}

/// Effective configuration loaded from `[plugins.webhook-notify.config]` and env overrides.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotifyConfig {
    /// Outbound payload format (`slack`, `discord`, or `generic`).
    #[serde(default)]
    pub format: WebhookFormat,
    /// Environment variable name holding the webhook URL.
    #[serde(default = "default_url_env")]
    pub url_env: String,
    /// Fallback webhook URL used only when the environment variable is unset or blank.
    #[serde(default)]
    pub url: Option<String>,
    /// Optional display username override for Slack or Discord.
    #[serde(default)]
    pub username: Option<String>,
    /// Optional channel override for Slack incoming webhooks.
    #[serde(default)]
    pub channel: Option<String>,
    /// Optional prefix prepended to notification titles.
    #[serde(default)]
    pub title_prefix: Option<String>,
    /// Whether to include release notes in `on_post_release` notifications.
    #[serde(default = "default_include_notes")]
    pub include_notes: bool,
    /// Maximum Unicode character length for details before truncation.
    #[serde(default = "default_max_notes_chars")]
    pub max_notes_chars: usize,
    /// Additional HTTP request headers sent with the webhook request.
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
}

impl Default for NotifyConfig {
    fn default() -> Self {
        Self {
            format: WebhookFormat::default(),
            url_env: default_url_env(),
            url: None,
            username: None,
            channel: None,
            title_prefix: None,
            include_notes: DEFAULT_INCLUDE_NOTES,
            max_notes_chars: DEFAULT_MAX_NOTES_CHARS,
            headers: BTreeMap::new(),
        }
    }
}

/// Severity classification attached to normalized notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NotificationStatus {
    /// Release completed successfully.
    Success,
    /// Informational lifecycle update such as prerelease promotion.
    Info,
    /// Mutation rolled back after an error.
    Warning,
    /// Post-tag publish step failed.
    Error,
}

impl NotificationStatus {
    /// Returns the canonical lowercase status name.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }

    /// Returns the Discord embed color integer for this status.
    pub const fn discord_color(&self) -> u32 {
        match self {
            Self::Success => 0x2ECC71,
            Self::Info => 0x3498DB,
            Self::Warning => 0xF39C12,
            Self::Error => 0xE74C3C,
        }
    }
}

/// Normalized notification derived from a Cutver lifecycle event payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    /// Canonical Cutver event name (for example `"on_post_release"`).
    pub event: &'static str,
    /// Severity classification.
    pub status: NotificationStatus,
    /// Notification title, including any configured prefix.
    pub title: String,
    /// Single-line summary suitable for plain-text fallbacks.
    pub summary: String,
    /// Ordered metadata fields rendered in structured outputs.
    pub fields: Vec<(String, String)>,
    /// Optional truncated details such as release notes or error diagnostics.
    pub details: Option<String>,
}

/// Protocol v1 response returned by `webhook-notify`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotifyResponse {
    /// Wire protocol version (`"1"`).
    pub protocol: String,
    /// Whether the HTTP webhook request was actually sent.
    pub sent: bool,
    /// Whether the invocation ran in dry-run mode.
    pub dry_run: bool,
    /// Lifecycle event name that was handled.
    pub event: String,
    /// Payload format selected for this notification.
    pub format: WebhookFormat,
    /// HTTP status code returned by the webhook endpoint, when sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_code: Option<u16>,
}
