//! Pure, host-testable HTTP contract helpers for the Gitea / Forgejo / Codeberg REST API v1.

use crate::checksum::sha256_digest;
use crate::error::PluginError;
use crate::types::ReleaseResponse;
use std::fmt::Write;

/// User-Agent header identifying this plugin.
pub const USER_AGENT: &str = "cutver-plugin-gitea-publish";

/// Accept media type for Gitea / Forgejo JSON responses.
pub const ACCEPT_JSON: &str = "application/json";

/// Suffix appended to server base URLs when normalizing them to API v1 roots.
pub const API_V1_SUFFIX: &str = "/api/v1";

/// Normalizes an API base URL by trimming whitespace and trailing slashes.
///
/// Requires an `http://` or `https://` scheme followed by a non-empty authority.
pub fn normalize_api_url(raw: &str) -> Result<String, PluginError> {
    let trimmed = raw.trim().trim_end_matches('/');
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"));
    let Some(after_scheme) = rest else {
        return Err(PluginError::InvalidApiUrl {
            url: raw.trim().to_string(),
        });
    };
    if after_scheme.is_empty() || after_scheme.starts_with('/') {
        return Err(PluginError::InvalidApiUrl {
            url: raw.trim().to_string(),
        });
    }
    Ok(trimmed.to_string())
}

/// Normalizes a server base URL and appends `/api/v1` only when not already present.
pub fn normalize_server_url(raw: &str) -> Result<String, PluginError> {
    let normalized = normalize_api_url(raw)?;
    if normalized.ends_with(API_V1_SUFFIX) {
        return Ok(normalized);
    }
    Ok(format!("{normalized}{API_V1_SUFFIX}"))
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

/// Normalizes and percent-encodes a Git tag path while preserving `/` separators.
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

/// Strips CR, LF, double quotes, and backslashes from a multipart filename parameter.
pub fn sanitize_multipart_filename(filename: &str) -> String {
    filename
        .chars()
        .filter(|ch| !matches!(ch, '\r' | '\n' | '"' | '\\'))
        .collect()
}

/// Builds a deterministic `multipart/form-data` payload for Gitea / Forgejo asset uploads.
///
/// The boundary is derived from the SHA-256 hex prefix of `bytes` and adjusted with a
/// numeric suffix if it ever appears inside `bytes`.
///
/// Returns `(boundary, body)` for a `Content-Type: multipart/form-data; boundary=<boundary>`
/// header.
pub fn build_multipart_attachment(
    filename: &str,
    content_type: &str,
    bytes: &[u8],
) -> (String, Vec<u8>) {
    let digest = sha256_digest(bytes);
    let base_boundary = format!("cutver-boundary-{}", &digest[..16]);
    let boundary = select_non_colliding_boundary(&base_boundary, bytes);

    let safe_filename = sanitize_multipart_filename(filename);
    let safe_content_type: String = content_type
        .chars()
        .filter(|ch| !matches!(ch, '\r' | '\n'))
        .collect();

    let preamble = format!(
        "--{boundary}\r\n\
         Content-Disposition: form-data; name=\"attachment\"; filename=\"{safe_filename}\"\r\n\
         Content-Type: {safe_content_type}\r\n\
         \r\n"
    );
    let epilogue = format!("\r\n--{boundary}--\r\n");

    let mut body = Vec::with_capacity(preamble.len() + bytes.len() + epilogue.len());
    body.extend_from_slice(preamble.as_bytes());
    body.extend_from_slice(bytes);
    body.extend_from_slice(epilogue.as_bytes());

    (boundary, body)
}

fn select_non_colliding_boundary(base_boundary: &str, bytes: &[u8]) -> String {
    let mut boundary = base_boundary.to_string();
    let mut suffix = 0u64;
    while contains_subslice(bytes, boundary.as_bytes()) {
        suffix += 1;
        boundary = format!("{base_boundary}-{suffix}");
    }
    boundary
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[cfg(test)]
mod tests;
