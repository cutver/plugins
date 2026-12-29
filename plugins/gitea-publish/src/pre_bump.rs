//! Preflight validation handlers (`on_pre_bump`, `on_pre_publish`, `on_pre_promote`).

use crate::client::GiteaClient;
use crate::config::resolve_api_url;
use crate::error::PluginError;
use crate::types::{PublishConfig, Repository};
use cutver_pdk::{PreBumpPayload, PreBumpResponse, PrePromotePayload, PrePublishPayload};

/// Validates credentials, API base URL, repository access, and tag uniqueness before bumping.
pub fn handle_pre_bump<C: GiteaClient + ?Sized>(
    payload: &PreBumpPayload,
    config: &PublishConfig,
    token: Option<&str>,
    client: &C,
) -> Result<PreBumpResponse, PluginError> {
    run_preflight(&payload.tag_name, true, config, token, client)
}

/// Validates credentials, API base URL, and repository access before publishing.
///
/// Intentionally skips remote tag collision checks because `cutver release publish --resume`
/// invokes `on_pre_publish` after the tag may already exist on the remote.
pub fn handle_pre_publish<C: GiteaClient + ?Sized>(
    payload: &PrePublishPayload,
    config: &PublishConfig,
    token: Option<&str>,
    client: &C,
) -> Result<PreBumpResponse, PluginError> {
    run_preflight(&payload.tag_name, false, config, token, client)
}

/// Validates credentials, API base URL, repository access, and tag uniqueness before promotion.
pub fn handle_pre_promote<C: GiteaClient + ?Sized>(
    payload: &PrePromotePayload,
    config: &PublishConfig,
    token: Option<&str>,
    client: &C,
) -> Result<PreBumpResponse, PluginError> {
    run_preflight(&payload.tag_name, true, config, token, client)
}

fn run_preflight<C: GiteaClient + ?Sized>(
    tag_name: &str,
    check_tag_collision: bool,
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

    // 5. Preflight tag collision check (skipped on resume-safe `on_pre_publish`)
    if !check_tag_collision {
        return Ok(PreBumpResponse {
            allow: true,
            reason: None,
        });
    }

    match client.tag_exists(&repo, tag_name) {
        Ok(true) => Ok(PreBumpResponse {
            allow: false,
            reason: Some(format!(
                "Release tag `{tag_name}` already exists on remote repository `{}`; bump aborted to prevent collision",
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
                "Failed to verify remote tag `{tag_name}` in `{}`: {err}",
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

    #[test]
    fn pre_publish_allows_existing_remote_tag_and_rejects_bad_auth_api_or_access() {
        let payload = PrePublishPayload {
            root_dir: ".".to_string(),
            version: "1.3.0".to_string(),
            tag_name: "v1.3.0".to_string(),
            commit_sha: "4f2c1ab8".to_string(),
            dry_run: false,
            package: None,
            channel: Some("stable".to_string()),
        };
        let config = sample_config(Some("https://codeberg.org/api/v1"), Some("cutver/plugins"));
        let mock_with_tag = MockGiteaClient::new().with_tag("v1.3.0");

        let allowed = handle_pre_publish(&payload, &config, Some("token"), &mock_with_tag).unwrap();
        assert!(allowed.allow);
        assert_eq!(allowed.reason, None);

        let missing_token = handle_pre_publish(&payload, &config, None, &mock_with_tag).unwrap();
        assert!(!missing_token.allow);
        assert!(missing_token.reason.unwrap().contains("GITEA_TOKEN"));

        let missing_api = handle_pre_publish(
            &payload,
            &sample_config(None, Some("cutver/plugins")),
            Some("token"),
            &mock_with_tag,
        )
        .unwrap();
        assert!(!missing_api.allow);
        assert!(missing_api.reason.unwrap().contains("api_url"));

        let mut denied_mock = MockGiteaClient::new().with_tag("v1.3.0");
        denied_mock.allow_access = false;
        let denied = handle_pre_publish(&payload, &config, Some("token"), &denied_mock).unwrap();
        assert!(!denied.allow);
        assert!(
            denied
                .reason
                .unwrap()
                .contains("Repository access check failed")
        );
    }

    #[test]
    fn pre_promote_checks_tag_collision() {
        let payload = PrePromotePayload {
            root_dir: ".".to_string(),
            current_version: "1.3.0-rc.1".to_string(),
            next_version: "1.3.0".to_string(),
            tag_name: "v1.3.0".to_string(),
            channel: "stable".to_string(),
            dry_run: false,
            package: None,
        };
        let config = sample_config(Some("https://codeberg.org/api/v1"), Some("cutver/plugins"));

        let ok_mock = MockGiteaClient::new();
        assert!(
            handle_pre_promote(&payload, &config, Some("token"), &ok_mock)
                .unwrap()
                .allow
        );

        let tag_mock = MockGiteaClient::new().with_tag("v1.3.0");
        let rejected = handle_pre_promote(&payload, &config, Some("token"), &tag_mock).unwrap();
        assert!(!rejected.allow);
        assert!(
            rejected
                .reason
                .unwrap()
                .contains("already exists on remote repository")
        );
    }
}
