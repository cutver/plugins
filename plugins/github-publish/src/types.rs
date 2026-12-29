//! Data Transfer Objects and configuration structures for `github-publish`.

use serde::{Deserialize, Serialize};

/// Canonical representation of a GitHub repository (`owner/repo`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Repository {
    pub owner: String,
    pub repo: String,
}

impl Repository {
    /// Parses a slug like `"owner/repo"` into a structured [`Repository`].
    pub fn parse(slug: &str) -> Result<Self, crate::error::PluginError> {
        let parts: Vec<&str> = slug.trim().split('/').collect();
        if parts.len() != 2 || parts[0].is_empty() || parts[1].is_empty() {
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

/// Request body for creating a GitHub Release (`POST /repos/{owner}/{repo}/releases`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateReleaseRequest {
    /// Tag name to target or create (e.g. `"v1.2.0"`).
    pub tag_name: String,
    /// Specifies the commitish value that determines where the Git tag is created from.
    /// Can be any branch or commit SHA. Unused if the Git tag already exists.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_commitish: Option<String>,
    /// The name of the release.
    pub name: String,
    /// Text describing the contents of the tag.
    pub body: String,
    /// `true` to create an unpublished release.
    pub draft: bool,
    /// `true` to identify the release as a prerelease.
    pub prerelease: bool,
    /// Controls whether GitHub marks the published release as `latest`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub make_latest: Option<MakeLatest>,
    /// Whether to automatically generate the name and body for this release.
    #[serde(default)]
    pub generate_release_notes: bool,
    /// If specified, also creates a discussion in the specified category.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discussion_category_name: Option<String>,
}

/// Request body for updating a GitHub Release (`PATCH /repos/{owner}/{repo}/releases/{release_id}`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateReleaseRequest {
    /// Updated tag name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag_name: Option<String>,
    /// Updated target commitish.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_commitish: Option<String>,
    /// Updated release title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Updated release body markdown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// Updated draft flag.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft: Option<bool>,
    /// Updated prerelease flag.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prerelease: Option<bool>,
    /// Updated `make_latest` control.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub make_latest: Option<MakeLatest>,
}

/// Minimal metadata for an asset already attached to a GitHub Release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseAssetInfo {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub browser_download_url: Option<String>,
}

/// Metadata returned by GitHub when uploading a release asset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UploadedAssetResponse {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub browser_download_url: Option<String>,
}

/// Relevant fields returned by GitHub when a release is created or fetched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseResponse {
    pub id: u64,
    pub tag_name: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    pub html_url: String,
    pub upload_url: String,
    #[serde(default)]
    pub assets: Vec<ReleaseAssetInfo>,
}

/// An asset to be uploaded to a release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetFile {
    /// Local path to the asset file.
    pub path: String,
    /// File name to display in the release (e.g. `"cutver-v0.1.0-x86_64.tar.gz"`).
    pub filename: String,
    /// File raw content bytes.
    pub bytes: Vec<u8>,
    /// Content-Type MIME string.
    pub content_type: String,
}

/// Controls whether GitHub marks a published release as the repository's latest release.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MakeLatest {
    True,
    False,
    Legacy,
}

impl std::str::FromStr for MakeLatest {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "true" => Ok(Self::True),
            "false" => Ok(Self::False),
            "legacy" => Ok(Self::Legacy),
            _ => Err("expected `true`, `false`, or `legacy`"),
        }
    }
}

/// Structured configuration for `github-publish`.
///
/// Unknown keys are rejected: a misspelled key silently falling back to its
/// default is how a fail-closed release pipeline publishes the wrong thing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublishConfig {
    /// GitHub repository slug (`"owner/repo"`). If omitted, read from `GITHUB_REPOSITORY`.
    #[serde(default)]
    pub repository: Option<String>,

    /// List of file paths or globs to upload as release assets.
    #[serde(default)]
    pub assets: Vec<String>,

    /// Whether to compute SHA-256 for all uploaded assets and attach a `checksums.txt`.
    /// Defaults to `true` if `assets` is non-empty.
    #[serde(default)]
    pub checksums: Option<bool>,

    /// Explicit override for draft release status. Defaults to `false`.
    #[serde(default)]
    pub draft: bool,

    /// Explicit override for prerelease. If `None`, automatically detected from SemVer.
    #[serde(default)]
    pub prerelease: Option<bool>,

    /// Explicit override for GitHub's `make_latest` field (`"true"`, `"false"`, `"legacy"`).
    /// When `None`, prereleases default to `"false"` and stable releases omit the field.
    #[serde(default)]
    pub make_latest: Option<MakeLatest>,

    /// Let GitHub generate the release body from the repository's pull requests.
    /// Only used when the host supplies no rendered entry; it never overrides one.
    #[serde(default)]
    pub generate_release_notes: bool,

    /// Release title template (e.g. `"{tag}"` or `"Release {version}"`).
    /// Defaults to `"{tag}"`.
    #[serde(default = "default_title_template")]
    pub title_template: String,

    /// Discussion category name to create release discussion.
    #[serde(default)]
    pub discussion_category_name: Option<String>,

    /// Target commitish (branch name or commit SHA). Defaults to None (repository default branch).
    #[serde(default)]
    pub target_commitish: Option<String>,
}

impl Default for PublishConfig {
    fn default() -> Self {
        Self {
            repository: None,
            assets: Vec::new(),
            checksums: None,
            draft: false,
            prerelease: None,
            make_latest: None,
            generate_release_notes: false,
            title_template: default_title_template(),
            discussion_category_name: None,
            target_commitish: None,
        }
    }
}

fn default_title_template() -> String {
    "{tag}".to_string()
}

/// Detects if a SemVer string represents a prerelease (e.g. `"1.0.0-rc.1"`, `"0.2.0-beta"`).
/// Build metadata after `+` is stripped before checking the prerelease separator `-`.
pub fn is_prerelease(version: &str) -> bool {
    let clean = version.trim().trim_start_matches('v');
    let without_build = clean.split_once('+').map_or(clean, |(before, _)| before);
    without_build
        .split_once('-')
        .is_some_and(|(_, pre)| !pre.is_empty())
}

/// Formats the release title substituting `{tag}` and `{version}`.
pub fn format_release_title(template: &str, tag_name: &str, version: &str) -> String {
    template
        .replace("{tag}", tag_name)
        .replace("{version}", version)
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
    fn rejects_invalid_repository_slug() {
        assert!(Repository::parse("").is_err());
        assert!(Repository::parse("cutver").is_err());
        assert!(Repository::parse("cutver/plugins/extra").is_err());
        assert!(Repository::parse("cutver/").is_err());
        assert!(Repository::parse("/plugins").is_err());
    }

    #[test]
    fn prerelease_detection() {
        assert!(!is_prerelease("1.0.0"));
        assert!(!is_prerelease("v0.13.0"));
        assert!(!is_prerelease("1.0.0+build-1"));
        assert!(!is_prerelease("1.0.0-"));
        assert!(is_prerelease("1.0.0-alpha.1"));
        assert!(is_prerelease("v0.14.0-rc.2"));
        assert!(is_prerelease("0.1.0-beta"));
        assert!(is_prerelease("1.0.0-canary.1+build-2"));
        assert!(is_prerelease("v2.3.0-preview.1"));
    }

    #[test]
    fn make_latest_serializes_and_parses() {
        use std::str::FromStr;

        assert_eq!(MakeLatest::from_str("true").unwrap(), MakeLatest::True);
        assert_eq!(MakeLatest::from_str(" FALSE ").unwrap(), MakeLatest::False);
        assert_eq!(MakeLatest::from_str("Legacy").unwrap(), MakeLatest::Legacy);
        assert!(MakeLatest::from_str("invalid").is_err());

        assert_eq!(
            serde_json::to_string(&MakeLatest::True).unwrap(),
            "\"true\""
        );
        assert_eq!(
            serde_json::to_string(&MakeLatest::False).unwrap(),
            "\"false\""
        );
        assert_eq!(
            serde_json::to_string(&MakeLatest::Legacy).unwrap(),
            "\"legacy\""
        );
    }

    #[test]
    fn format_title_substitution() {
        assert_eq!(format_release_title("{tag}", "v1.0.0", "1.0.0"), "v1.0.0");
        assert_eq!(
            format_release_title("Release {version} ({tag})", "v1.0.0", "1.0.0"),
            "Release 1.0.0 (v1.0.0)"
        );
    }
}
