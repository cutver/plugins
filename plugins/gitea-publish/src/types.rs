//! Data transfer objects and configuration structures for `gitea-publish`.

use serde::{Deserialize, Serialize};

/// Canonical representation of a Gitea / Forgejo / Codeberg repository (`owner/repo`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Repository {
    pub owner: String,
    pub repo: String,
}

impl Repository {
    /// Parses a slug like `"owner/repo"` into a validated [`Repository`].
    ///
    /// Requires exactly two non-empty segments with no whitespace and no `..` traversal.
    pub fn parse(slug: &str) -> Result<Self, crate::error::PluginError> {
        let trimmed = slug.trim();
        let parts: Vec<&str> = trimmed.split('/').collect();
        let invalid = parts.len() != 2
            || parts.iter().any(|segment| {
                segment.is_empty()
                    || *segment == "."
                    || *segment == ".."
                    || segment.contains("..")
                    || segment.chars().any(char::is_whitespace)
            });
        if invalid {
            return Err(crate::error::PluginError::InvalidRepository(
                slug.to_string(),
            ));
        }
        Ok(Self {
            owner: parts[0].to_string(),
            repo: parts[1].to_string(),
        })
    }

    /// Formats as `"owner/repo"`.
    pub fn as_slug(&self) -> String {
        format!("{}/{}", self.owner, self.repo)
    }
}

/// Request body for creating a release (`POST /repos/{owner}/{repo}/releases`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateReleaseRequest {
    /// Tag name to target or create (e.g. `"v1.2.0"`).
    pub tag_name: String,
    /// Optional branch or commit SHA where the Git tag is created from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_commitish: Option<String>,
    /// Display title of the release.
    pub name: String,
    /// Markdown release notes body.
    pub body: String,
    /// `true` to create an unpublished draft release.
    pub draft: bool,
    /// `true` to mark the release as a prerelease.
    pub prerelease: bool,
}

/// Request body for updating a release (`PATCH /repos/{owner}/{repo}/releases/{id}`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateReleaseRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_commitish: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prerelease: Option<bool>,
}

/// Metadata for an asset attached to a Gitea / Forgejo release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseAssetInfo {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub browser_download_url: String,
}

/// Relevant fields returned by Gitea / Forgejo when a release is created, updated, or fetched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseResponse {
    pub id: u64,
    pub tag_name: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub html_url: String,
    #[serde(default)]
    pub upload_url: String,
    #[serde(default)]
    pub assets: Vec<ReleaseAssetInfo>,
}

/// An asset payload ready to upload to a release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetFile {
    /// Local path to the asset file.
    pub path: String,
    /// Display filename for the uploaded release asset.
    pub filename: String,
    /// Raw file content bytes.
    pub bytes: Vec<u8>,
    /// Content-Type MIME string.
    pub content_type: String,
}

/// Structured configuration for `[plugins.gitea-publish.config]`.
///
/// Unknown keys are rejected so a typo cannot silently fall back to defaults.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublishConfig {
    /// Gitea / Forgejo REST API v1 base URL (e.g. `"https://codeberg.org/api/v1"`).
    #[serde(default)]
    pub api_url: Option<String>,

    /// Repository slug (`"owner/repo"`).
    #[serde(default)]
    pub repository: Option<String>,

    /// List of file paths or globs to upload as release assets.
    #[serde(default)]
    pub assets: Vec<String>,

    /// Whether to compute SHA-256 for uploaded assets and attach `checksums.txt`.
    /// Defaults to `true` when `assets` is non-empty.
    #[serde(default)]
    pub checksums: Option<bool>,

    /// Explicit override for draft release status. Defaults to `false`.
    #[serde(default)]
    pub draft: bool,

    /// Explicit override for prerelease flag. If `None`, derived from SemVer.
    #[serde(default)]
    pub prerelease: Option<bool>,

    /// Release title template (supports `{tag}` and `{version}`). Defaults to `"{tag}"`.
    #[serde(default = "default_title_template")]
    pub title_template: String,

    /// Target commitish (branch name or commit SHA).
    #[serde(default)]
    pub target_commitish: Option<String>,
}

impl Default for PublishConfig {
    fn default() -> Self {
        Self {
            api_url: None,
            repository: None,
            assets: Vec::new(),
            checksums: None,
            draft: false,
            prerelease: None,
            title_template: default_title_template(),
            target_commitish: None,
        }
    }
}

fn default_title_template() -> String {
    "{tag}".to_string()
}

/// Detects if a SemVer string represents a prerelease (e.g. `"1.0.0-rc.1"`).
/// Build metadata after `+` is stripped before checking the prerelease separator `-`.
pub fn is_prerelease(version: &str) -> bool {
    let clean = version.trim().trim_start_matches('v');
    let without_build = clean.split_once('+').map_or(clean, |(before, _)| before);
    without_build
        .split_once('-')
        .is_some_and(|(_, pre)| !pre.is_empty())
}

/// Formats the release title by substituting `{tag}` and `{version}`.
pub fn format_release_title(template: &str, tag_name: &str, version: &str) -> String {
    template
        .replace("{tag}", tag_name)
        .replace("{version}", version)
}

/// Normalizes CRLF and CR line endings to LF for stable body comparisons.
pub fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Converts an empty string into `None` and a non-empty string into `Some(String)`.
pub fn opt_non_empty(value: &str) -> Option<String> {
    if value.is_empty() {
        return None;
    }
    Some(value.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_repository_slug() {
        let repo = Repository::parse("cutver/plugins").unwrap();
        assert_eq!(repo.owner, "cutver");
        assert_eq!(repo.repo, "plugins");
        assert_eq!(repo.as_slug(), "cutver/plugins");
    }

    #[test]
    fn rejects_invalid_repository_slugs() {
        for invalid in [
            "",
            "   ",
            "cutver",
            "cutver/plugins/extra",
            "cutver/",
            "/plugins",
            "../plugins",
            "cutver/..",
            "./plugins",
            "cutver/.",
            "cutver/a..b",
            "cut ver/plugins",
        ] {
            assert!(
                Repository::parse(invalid).is_err(),
                "expected `{invalid}` to be rejected"
            );
        }
    }

    #[test]
    fn detects_semver_prereleases() {
        assert!(!is_prerelease("1.0.0"));
        assert!(!is_prerelease("v0.13.0"));
        assert!(!is_prerelease("1.0.0+build-1"));
        assert!(!is_prerelease("1.0.0-"));
        assert!(is_prerelease("1.0.0-alpha.1"));
        assert!(is_prerelease("v0.14.0-rc.2"));
        assert!(is_prerelease("1.0.0-canary.1+build-2"));
    }

    #[test]
    fn formats_release_title_template() {
        assert_eq!(format_release_title("{tag}", "v1.0.0", "1.0.0"), "v1.0.0");
        assert_eq!(
            format_release_title("Release {version} ({tag})", "v1.0.0", "1.0.0"),
            "Release 1.0.0 (v1.0.0)"
        );
    }

    #[test]
    fn normalizes_crlf_and_cr_to_lf() {
        assert_eq!(normalize_newlines("a\r\nb\rc\nd"), "a\nb\nc\nd");
    }
}
