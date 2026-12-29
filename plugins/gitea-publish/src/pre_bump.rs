//! Pre-bump validation handler (`on_pre_bump` lifecycle event).

use crate::client::GiteaClient;
use crate::config::resolve_api_url;
use crate::error::PluginError;
use crate::types::{PublishConfig, Repository};
use cutver_pdk::{PreBumpPayload, PreBumpResponse};

/// Validates credentials, API base URL, repository access, and tag uniqueness before bumping.
pub fn handle_pre_bump<C: GiteaClient + ?Sized>(
    payload: &PreBumpPayload,
    config: &PublishConfig,
    token: Option<&str>,
    client: &C,
) -> Result<PreBumpResponse, PluginError> {
    // 1. Verify token presence
    if !token.is_some_and(|value| !value.trim().is_empty()) {
        return Ok(PreBumpResponse {
            allow: false,
            reason: Some(
                "Missing authentication token: ensure GITEA_TOKEN, FORGEJO_TOKEN, or CODEBERG_TOKEN is declared in [plugins.gitea-publish.permissions.env] and set in the environment"
                    .to_string(),
            ),
        });
    }

    // 2. Verify API base URL presence and scheme
    if let Err(err) = resolve_api_url(config) {
        return Ok(PreBumpResponse {
            allow: false,
            reason: Some(err.to_string()),
        });
    }

    // 3. Resolve and validate repository slug
    let Some(repo_slug) = config
        .repository
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return Ok(PreBumpResponse {
            allow: false,
            reason: Some(
                "Missing repository: configure `repository = \"owner/repo\"` in cutver.toml or set GITEA_REPOSITORY, FORGEJO_REPOSITORY, or GITHUB_REPOSITORY"
                    .to_string(),
            ),
        });
    };

    let repo = match Repository::parse(repo_slug) {
        Ok(repo) => repo,
        Err(err) => {
            return Ok(PreBumpResponse {
                allow: false,
                reason: Some(format!("Invalid repository slug `{repo_slug}`: {err}")),
            });
        }
    };

    // 4. Preflight repository access check
    if let Err(err) = client.check_repository_access(&repo) {
        return Ok(PreBumpResponse {
            allow: false,
            reason: Some(format!(
                "Repository access check failed for `{}`: {err}",
                repo.as_slug()
            )),
        });
    }

    // 5. Preflight tag collision check
    match client.tag_exists(&repo, &payload.tag_name) {
        Ok(true) => Ok(PreBumpResponse {
            allow: false,
            reason: Some(format!(
                "Release tag `{}` already exists on remote repository `{}`; bump aborted to prevent collision",
                payload.tag_name,
                repo.as_slug()
            )),
        }),
        Ok(false) => Ok(PreBumpResponse {
            allow: true,
            reason: None,
        }),
        Err(err) => Ok(PreBumpResponse {
            allow: false,
            reason: Some(format!(
                "Failed to verify remote tag `{}` in `{}`: {err}",
                payload.tag_name,
                repo.as_slug()
            )),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::MockGiteaClient;

    fn sample_payload(tag_name: &str) -> PreBumpPayload {
        PreBumpPayload {
            root_dir: ".".to_string(),
            current_version: "0.1.0".to_string(),
            next_version: "0.2.0".to_string(),
            bump_level: "minor".to_string(),
            tag_name: tag_name.to_string(),
            dry_run: false,
        }
    }

    fn sample_config(api_url: Option<&str>, repo: Option<&str>) -> PublishConfig {
        PublishConfig {
            api_url: api_url.map(String::from),
            repository: repo.map(String::from),
            ..Default::default()
        }
    }

    #[test]
    fn rejects_when_token_is_missing_or_blank() {
        let payload = sample_payload("v0.2.0");
        let config = sample_config(Some("https://codeberg.org/api/v1"), Some("cutver/plugins"));
        let mock = MockGiteaClient::new();

        let missing = handle_pre_bump(&payload, &config, None, &mock).unwrap();
        assert!(!missing.allow);
        assert!(missing.reason.unwrap().contains("GITEA_TOKEN"));

        let blank = handle_pre_bump(&payload, &config, Some("   "), &mock).unwrap();
        assert!(!blank.allow);
    }

    #[test]
    fn rejects_when_api_url_is_missing() {
        let payload = sample_payload("v0.2.0");
        let config = sample_config(None, Some("cutver/plugins"));
        let mock = MockGiteaClient::new();

        let res = handle_pre_bump(&payload, &config, Some("token"), &mock).unwrap();
        assert!(!res.allow);
        let reason = res.reason.unwrap();
        assert!(reason.contains("api_url"));
        assert!(reason.contains("https://codeberg.org/api/v1"));
    }

    #[test]
    fn rejects_when_repository_is_missing_or_invalid() {
        let payload = sample_payload("v0.2.0");
        let mock = MockGiteaClient::new();

        let missing = handle_pre_bump(
            &payload,
            &sample_config(Some("https://codeberg.org/api/v1"), None),
            Some("token"),
            &mock,
        )
        .unwrap();
        assert!(!missing.allow);
        assert!(missing.reason.unwrap().contains("Missing repository"));

        let invalid = handle_pre_bump(
            &payload,
            &sample_config(Some("https://codeberg.org/api/v1"), Some("owner/..")),
            Some("token"),
            &mock,
        )
        .unwrap();
        assert!(!invalid.allow);
        assert!(invalid.reason.unwrap().contains("Invalid repository slug"));
    }

    #[test]
    fn rejects_when_access_denied_or_tag_exists() {
        let payload = sample_payload("v0.2.0");
        let config = sample_config(Some("https://codeberg.org/api/v1"), Some("cutver/plugins"));

        let mut denied_mock = MockGiteaClient::new();
        denied_mock.allow_access = false;
        let denied = handle_pre_bump(&payload, &config, Some("token"), &denied_mock).unwrap();
        assert!(!denied.allow);
        assert!(
            denied
                .reason
                .unwrap()
                .contains("Repository access check failed")
        );

        let tag_mock = MockGiteaClient::new().with_tag("v0.2.0");
        let collision = handle_pre_bump(&payload, &config, Some("token"), &tag_mock).unwrap();
        assert!(!collision.allow);
        assert!(
            collision
                .reason
                .unwrap()
                .contains("already exists on remote repository")
        );
    }

    #[test]
    fn allows_bump_when_all_checks_pass() {
        let payload = sample_payload("v0.2.0");
        let config = sample_config(Some("https://codeberg.org/api/v1"), Some("cutver/plugins"));
        let mock = MockGiteaClient::new().with_tag("v0.1.0");

        let res = handle_pre_bump(&payload, &config, Some("token"), &mock).unwrap();
        assert!(res.allow);
        assert_eq!(res.reason, None);
    }
}
