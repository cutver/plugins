//! Data Transfer Objects and configuration structures for `gitlab-publish`.

use crate::error::PluginError;
use crate::http_contract::encode_project_path;
use serde::{Deserialize, Serialize};

/// Authentication credential sent to the GitLab REST API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitLabAuth {
    /// Personal, project, or group access token (`GITLAB_TOKEN`).
    PrivateToken(String),
    /// GitLab CI job token (`CI_JOB_TOKEN`).
    JobToken(String),
}

impl GitLabAuth {
    /// Resolves authentication preferring `GITLAB_TOKEN` over `CI_JOB_TOKEN`.
    pub fn from_tokens(private_token: Option<&str>, job_token: Option<&str>) -> Option<Self> {
        if let Some(token) = private_token.map(str::trim).filter(|s| !s.is_empty()) {
            return Some(Self::PrivateToken(token.to_string()));
        }
        if let Some(token) = job_token.map(str::trim).filter(|s| !s.is_empty()) {
            return Some(Self::JobToken(token.to_string()));
        }
        None
    }

    /// Resolves authentication from an environment lookup function.
    pub fn from_env<F>(env_lookup: &F) -> Option<Self>
    where
        F: Fn(&str) -> Option<String>,
    {
        let private = env_lookup("GITLAB_TOKEN");
        let job = env_lookup("CI_JOB_TOKEN");
        Self::from_tokens(private.as_deref(), job.as_deref())
    }

    /// Returns the HTTP header name and value for this credential.
    pub fn header(&self) -> (&'static str, &str) {
        match self {
            Self::PrivateToken(token) => ("PRIVATE-TOKEN", token.as_str()),
            Self::JobToken(token) => ("JOB-TOKEN", token.as_str()),
        }
    }
}

/// Canonical validated GitLab project identifier (numeric ID or nested namespace path).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectRef(String);

impl ProjectRef {
    /// Parses and validates a project identifier such as `"12345"` or `"group/subgroup/repo"`.
    pub fn parse(raw: &str) -> Result<Self, PluginError> {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed.starts_with('/')
            || trimmed.ends_with('/')
            || trimmed
                .split('/')
                .any(|segment| segment.is_empty() || segment == "..")
        {
            return Err(PluginError::InvalidProject(raw.to_string()));
        }
        Ok(Self(trimmed.to_string()))
    }

    /// Returns the raw project identifier string.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Returns the URL-encoded project identifier with `/` encoded as `%2F`.
    pub fn encoded(&self) -> String {
        encode_project_path(&self.0)
    }
}

/// Request body for creating a GitLab Release (`POST /projects/:id/releases`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateReleaseRequest {
    pub tag_name: String,
    pub name: String,
    pub description: String,
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    pub git_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub milestones: Vec<String>,
}

/// Request body for updating a GitLab Release (`PUT /projects/:id/releases/:tag_name`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateReleaseRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub milestones: Vec<String>,
}

/// Hypermedia links embedded in a GitLab release response.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseLinks {
    #[serde(rename = "self", default, skip_serializing_if = "Option::is_none")]
    pub self_url: Option<String>,
}

/// One asset link attached to a GitLab release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseLink {
    pub id: u64,
    pub name: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direct_asset_url: Option<String>,
}

/// Container for release assets returned by the GitLab Releases API.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseAssets {
    #[serde(default)]
    pub links: Vec<ReleaseLink>,
}

/// Relevant fields returned by GitLab when a release is created, updated, or fetched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseResponse {
    pub tag_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(rename = "_links", default)]
    pub links: ReleaseLinks,
    #[serde(default)]
    pub assets: ReleaseAssets,
}

impl ReleaseResponse {
    /// Returns the web URL of the release when reported by GitLab.
    pub fn self_url(&self) -> Option<&str> {
        self.links.self_url.as_deref()
    }

    /// Finds an existing asset link matching `name`.
    pub fn find_link(&self, name: &str) -> Option<&ReleaseLink> {
        self.assets.links.iter().find(|link| link.name == name)
    }
}

/// Request body for `POST /projects/:id/releases/:tag_name/assets/links`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CreateAssetLinkRequest<'a> {
    pub name: &'a str,
    pub url: &'a str,
    pub link_type: &'static str,
}

/// An asset to be uploaded to the GitLab Generic Package Registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetFile {
    /// Local path to the asset file.
    pub path: String,
    /// File name to display in the release and package registry.
    pub filename: String,
    /// Raw file bytes.
    pub bytes: Vec<u8>,
    /// MIME content type.
    pub content_type: String,
}

/// Structured configuration for `gitlab-publish`.
///
/// Unknown keys are rejected so a misspelled key never silently falls back to a default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublishConfig {
    /// GitLab project identifier (numeric ID or `"group/subgroup/repo"`).
    #[serde(default)]
    pub project: Option<String>,

    /// GitLab API v4 base URL (defaults to `"https://gitlab.com/api/v4"`).
    #[serde(default)]
    pub api_url: Option<String>,

    /// List of file paths or globs to upload as release assets.
    #[serde(default)]
    pub assets: Vec<String>,

    /// Whether to compute SHA-256 for all uploaded assets and attach `checksums.txt`.
    /// Defaults to `true` when `assets` is non-empty.
    #[serde(default)]
    pub checksums: Option<bool>,

    /// Release title template (supports `{tag}` and `{version}`). Defaults to `"{tag}"`.
    #[serde(default = "default_title_template")]
    pub title_template: String,

    /// Generic Package Registry package name. Defaults to `"releases"`.
    #[serde(default = "default_package_name")]
    pub package_name: String,

    /// Optional milestone titles to associate with newly created releases.
    #[serde(default)]
    pub milestones: Vec<String>,

    /// Optional Git ref (branch, tag, or commit SHA) for creating the tag if absent.
    #[serde(default)]
    pub ref_name: Option<String>,
}

impl Default for PublishConfig {
    fn default() -> Self {
        Self {
            project: None,
            api_url: None,
            assets: Vec::new(),
            checksums: None,
            title_template: default_title_template(),
            package_name: default_package_name(),
            milestones: Vec::new(),
            ref_name: None,
        }
    }
}

fn default_title_template() -> String {
    "{tag}".to_string()
}

fn default_package_name() -> String {
    "releases".to_string()
}

/// Validates a GitLab Generic Package Registry package name (`[a-zA-Z0-9._-]+`, non-empty).
pub fn validate_package_name(name: &str) -> Result<(), PluginError> {
    let valid = !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'));
    if !valid {
        return Err(PluginError::InvalidPackageName(name.to_string()));
    }
    Ok(())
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
    fn auth_prefers_private_token_over_job_token() {
        let auth = GitLabAuth::from_tokens(Some("glpat-abc"), Some("job-xyz")).unwrap();
        assert_eq!(auth.header(), ("PRIVATE-TOKEN", "glpat-abc"));

        let fallback = GitLabAuth::from_tokens(Some("   "), Some("job-xyz")).unwrap();
        assert_eq!(fallback.header(), ("JOB-TOKEN", "job-xyz"));

        assert!(GitLabAuth::from_tokens(None, None).is_none());
        assert!(GitLabAuth::from_tokens(Some(""), Some("  ")).is_none());
    }

    #[test]
    fn parses_numeric_and_nested_project_identifiers() {
        let numeric = ProjectRef::parse("12345").unwrap();
        assert_eq!(numeric.as_str(), "12345");
        assert_eq!(numeric.encoded(), "12345");

        let nested = ProjectRef::parse("group/subgroup/repo").unwrap();
        assert_eq!(nested.as_str(), "group/subgroup/repo");
        assert_eq!(nested.encoded(), "group%2Fsubgroup%2Frepo");
    }

    #[test]
    fn rejects_invalid_project_identifiers() {
        assert!(ProjectRef::parse("").is_err());
        assert!(ProjectRef::parse("   ").is_err());
        assert!(ProjectRef::parse("/group/repo").is_err());
        assert!(ProjectRef::parse("group/repo/").is_err());
        assert!(ProjectRef::parse("group//repo").is_err());
        assert!(ProjectRef::parse("group/../repo").is_err());
        assert!(ProjectRef::parse("..").is_err());
    }

    #[test]
    fn validates_package_name() {
        assert!(validate_package_name("releases").is_ok());
        assert!(validate_package_name("my-app_1.0").is_ok());
        assert!(validate_package_name("").is_err());
        assert!(validate_package_name("bad/name").is_err());
        assert!(validate_package_name("has space").is_err());
        assert!(validate_package_name("bad@name").is_err());
    }

    #[test]
    fn format_title_substitution() {
        assert_eq!(format_release_title("{tag}", "v1.0.0", "1.0.0"), "v1.0.0");
        assert_eq!(
            format_release_title("Release {version} ({tag})", "v1.0.0", "1.0.0"),
            "Release 1.0.0 (v1.0.0)"
        );
    }

    #[test]
    fn create_release_request_serializes_ref_and_skips_empty_milestones() {
        let req = CreateReleaseRequest {
            tag_name: "v1.0.0".to_string(),
            name: "v1.0.0".to_string(),
            description: "notes".to_string(),
            git_ref: Some("abc123".to_string()),
            milestones: Vec::new(),
        };
        let json = serde_json::to_value(&req).unwrap();
        assert_eq!(json["ref"], "abc123");
        assert!(json.get("milestones").is_none());
    }
}
