//! Pure, host-testable HTTP contract helpers for the GitLab REST API v4.

use crate::error::PluginError;
use crate::types::ProjectRef;
use std::fmt::Write;

/// Default GitLab.com REST API v4 base URL.
pub const DEFAULT_API_BASE: &str = "https://gitlab.com/api/v4";

/// User-Agent header identifying this plugin.
pub const USER_AGENT: &str = "cutver-plugin-gitlab-publish";

/// Validates and trims a GitLab API base URL.
pub fn normalize_api_base(raw: &str) -> Result<String, PluginError> {
    let trimmed = raw.trim().trim_end_matches('/');
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"));
    let Some(after_scheme) = rest else {
        return Err(PluginError::InvalidApiUrl(raw.to_string()));
    };
    if after_scheme.is_empty() {
        return Err(PluginError::InvalidApiUrl(raw.to_string()));
    }
    Ok(trimmed.to_string())
}

/// Resolves the GitLab API base URL following precedence:
/// `config.api_url` -> `GITLAB_API_URL` -> `CI_API_V4_URL` -> `DEFAULT_API_BASE`.
pub fn resolve_api_base<F>(
    config_api_url: Option<&str>,
    env_lookup: &F,
) -> Result<String, PluginError>
where
    F: Fn(&str) -> Option<String>,
{
    let candidate = config_api_url
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| {
            env_lookup("GITLAB_API_URL")
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        })
        .or_else(|| {
            env_lookup("CI_API_V4_URL")
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        });

    match candidate {
        Some(url) => normalize_api_base(&url),
        None => Ok(DEFAULT_API_BASE.to_string()),
    }
}

/// Percent-encodes a URL path or query component keeping RFC 3986 unreserved bytes unencoded.
pub fn percent_encode_component(input: &str) -> String {
    let mut encoded = String::with_capacity(input.len());
    for byte in input.bytes() {
        let is_unreserved =
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~');
        if is_unreserved {
            encoded.push(byte as char);
            continue;
        }
        let _ = write!(encoded, "%{byte:02X}");
    }
    encoded
}

/// Percent-encodes a GitLab project identifier (`/` becomes `%2F`, numeric IDs stay intact).
pub fn encode_project_path(project: &str) -> String {
    percent_encode_component(project)
}

/// Normalizes and percent-encodes a Git tag for GitLab REST API v4 path segments.
pub fn encode_tag_path(tag: &str) -> String {
    let clean_tag = tag.strip_prefix("refs/tags/").unwrap_or(tag);
    percent_encode_component(clean_tag)
}

/// Derives a valid GitLab Generic Package Registry version string from a Git tag.
///
/// Strips everything up to and including the last `-v` (or a leading `v`),
/// replaces characters outside `[a-zA-Z0-9._+-]` with `-`, and falls back to
/// `"0.0.0"` if the result is empty.
pub fn derive_package_version(tag: &str) -> String {
    let trimmed = tag.trim();
    let without_prefix = match trimmed.rfind("-v") {
        Some(idx) => &trimmed[idx + 2..],
        None => trimmed.strip_prefix('v').unwrap_or(trimmed),
    };
    let sanitized: String = without_prefix
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '+' | '-') {
                ch
            } else {
                '-'
            }
        })
        .collect();
    if sanitized.is_empty() {
        "0.0.0".to_string()
    } else {
        sanitized
    }
}

/// Builds the download/upload URL for a file in the GitLab Generic Package Registry.
pub fn generic_package_url(
    api_base: &str,
    project: &ProjectRef,
    package_name: &str,
    package_version: &str,
    filename: &str,
) -> String {
    format!(
        "{}/projects/{}/packages/generic/{}/{}/{}",
        api_base.trim_end_matches('/'),
        project.encoded(),
        percent_encode_component(package_name),
        percent_encode_component(package_version),
        percent_encode_component(filename),
    )
}

/// Normalizes CRLF and lone CR line endings to LF for stable release-note comparison.
pub fn normalize_line_endings(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

#[cfg(test)]
mod tests;
