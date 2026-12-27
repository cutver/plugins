//! Pure, host-testable HTTP contract helpers for the GitHub REST API.

use crate::types::ReleaseResponse;
use std::fmt::Write;

/// Pinned GitHub REST API version header sent with every request.
pub const GITHUB_API_VERSION: &str = "2022-11-28";

/// User-Agent header identifying this plugin.
pub const USER_AGENT: &str = "cutver-plugin-github-publish";

/// Accept media type for GitHub REST JSON responses.
pub const ACCEPT_GITHUB_JSON: &str = "application/vnd.github+json";

/// Strips URI template suffixes like `{?name,label}` from a GitHub upload URL.
pub fn clean_upload_url(template: &str) -> &str {
    match template.find('{') {
        Some(idx) => &template[..idx],
        None => template,
    }
}

/// Percent-encodes a query parameter value using RFC 3986 unreserved characters.
pub fn percent_encode_query_value(input: &str) -> String {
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

/// Normalizes and percent-encodes a Git tag ref path while preserving `/` separators.
pub fn encode_tag_path(tag: &str) -> String {
    let clean_tag = tag.strip_prefix("refs/tags/").unwrap_or(tag);
    clean_tag
        .split('/')
        .map(percent_encode_query_value)
        .collect::<Vec<_>>()
        .join("/")
}

/// Finds the first release matching `tag` in a `GET /repos/{owner}/{repo}/releases` response.
pub fn find_matching_release_in_list(
    body: &[u8],
    tag: &str,
) -> Result<Option<ReleaseResponse>, String> {
    let releases: Vec<ReleaseResponse> = serde_json::from_slice(body)
        .map_err(|err| format!("failed to parse releases list: {err}"))?;
    Ok(releases.into_iter().find(|item| item.tag_name == tag))
}

#[cfg(test)]
mod tests;
