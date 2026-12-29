//! Preflight validation handlers (`on_pre_bump`, `on_pre_publish`, `on_pre_promote`).

use crate::client::GitLabClient;
use crate::error::PluginError;
use crate::types::{GitLabAuth, ProjectRef, PublishConfig};
use cutver_pdk::{PreBumpPayload, PreBumpResponse, PrePromotePayload, PrePublishPayload};

/// Validates GitLab credentials, project access, and tag uniqueness before file mutations.
pub fn handle_pre_bump<C: GitLabClient + ?Sized>(
    payload: &PreBumpPayload,
    config: &PublishConfig,
    auth: Option<&GitLabAuth>,
    client: &C,
) -> Result<PreBumpResponse, PluginError> {
    run_preflight(&payload.tag_name, true, config, auth, client)
}

/// Validates GitLab credentials and project access before publishing.
///
/// Intentionally skips remote tag collision checks because `cutver release publish --resume`
/// invokes `on_pre_publish` after the tag may already exist on the remote.
pub fn handle_pre_publish<C: GitLabClient + ?Sized>(
    payload: &PrePublishPayload,
    config: &PublishConfig,
    auth: Option<&GitLabAuth>,
    client: &C,
) -> Result<PreBumpResponse, PluginError> {
    run_preflight(&payload.tag_name, false, config, auth, client)
}

/// Validates GitLab credentials, project access, and tag uniqueness before promotion.
pub fn handle_pre_promote<C: GitLabClient + ?Sized>(
    payload: &PrePromotePayload,
    config: &PublishConfig,
    auth: Option<&GitLabAuth>,
    client: &C,
) -> Result<PreBumpResponse, PluginError> {
    run_preflight(&payload.tag_name, true, config, auth, client)
}

fn run_preflight<C: GitLabClient + ?Sized>(
    tag_name: &str,
    check_tag_collision: bool,
    config: &PublishConfig,
    auth: Option<&GitLabAuth>,
    client: &C,
) -> Result<PreBumpResponse, PluginError> {
    if auth.is_none() {
        return Ok(PreBumpResponse {
            allow: false,
            reason: Some(
                "Missing GitLab token: ensure GITLAB_TOKEN or CI_JOB_TOKEN is declared in [plugins.gitlab-publish.permissions.env] and set in the environment".to_string(),
            ),
        });
    }

    let project_raw = match config.project.as_deref().map(str::trim) {
        Some(value) if !value.is_empty() => value,
        _ => {
            return Ok(PreBumpResponse {
                allow: false,
                reason: Some(
                    "Missing GitLab project: configure `project` in cutver.toml or set GITLAB_PROJECT, CI_PROJECT_ID, or CI_PROJECT_PATH".to_string(),
                ),
            });
        }
    };

    let project = match ProjectRef::parse(project_raw) {
        Ok(parsed) => parsed,
        Err(err) => {
            return Ok(PreBumpResponse {
                allow: false,
                reason: Some(format!("Invalid GitLab project `{project_raw}`: {err}")),
            });
        }
    };

    if let Err(err) = client.check_project_access(&project) {
        return Ok(PreBumpResponse {
            allow: false,
            reason: Some(format!(
                "Project access check failed for `{}`: {err}",
                project.as_str()
            )),
        });
    }

    if !check_tag_collision {
        return Ok(PreBumpResponse {
            allow: true,
            reason: None,
        });
    }

    match client.tag_exists(&project, tag_name) {
        Ok(true) => Ok(PreBumpResponse {
            allow: false,
            reason: Some(format!(
                "Release tag `{tag_name}` already exists on remote project `{}`; bump aborted to prevent collision",
                project.as_str()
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
                project.as_str()
            )),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::MockGitLabClient;

    fn sample_payload(tag_name: &str, dry_run: bool) -> PreBumpPayload {
        PreBumpPayload {
            root_dir: ".".to_string(),
            current_version: "0.1.0".to_string(),
            next_version: "0.2.0".to_string(),
            bump_level: "minor".to_string(),
            tag_name: tag_name.to_string(),
            dry_run,
        }
    }

    fn sample_config(project: Option<&str>) -> PublishConfig {
        PublishConfig {
            project: project.map(String::from),
            ..Default::default()
        }
    }

    fn private_auth() -> GitLabAuth {
        GitLabAuth::PrivateToken("glpat-test".to_string())
    }

    #[test]
    fn rejects_when_token_is_missing() {
        let payload = sample_payload("v0.2.0", false);
        let config = sample_config(Some("group/subgroup/repo"));
        let mock = MockGitLabClient::new();

        let res = handle_pre_bump(&payload, &config, None, &mock).unwrap();
        assert!(!res.allow);
        assert!(res.reason.unwrap().contains("Missing GitLab token"));
    }

    #[test]
    fn rejects_when_project_is_missing() {
        let payload = sample_payload("v0.2.0", false);
        let config = sample_config(None);
        let mock = MockGitLabClient::new();
        let auth = private_auth();

        let res = handle_pre_bump(&payload, &config, Some(&auth), &mock).unwrap();
        assert!(!res.allow);
        assert!(res.reason.unwrap().contains("Missing GitLab project"));
    }

    #[test]
    fn rejects_when_project_is_invalid() {
        let payload = sample_payload("v0.2.0", false);
        let config = sample_config(Some("group/../repo"));
        let mock = MockGitLabClient::new();
        let auth = private_auth();

        let res = handle_pre_bump(&payload, &config, Some(&auth), &mock).unwrap();
        assert!(!res.allow);
        assert!(res.reason.unwrap().contains("Invalid GitLab project"));
    }

    #[test]
    fn rejects_when_project_access_fails() {
        let payload = sample_payload("v0.2.0", false);
        let config = sample_config(Some("12345"));
        let mut mock = MockGitLabClient::new();
        mock.allow_access = false;
        let auth = private_auth();

        let res = handle_pre_bump(&payload, &config, Some(&auth), &mock).unwrap();
        assert!(!res.allow);
        assert!(res.reason.unwrap().contains("Project access check failed"));
    }

    #[test]
    fn rejects_when_tag_already_exists() {
        let payload = sample_payload("v0.2.0", false);
        let config = sample_config(Some("group/repo"));
        let mock = MockGitLabClient::new().with_tag("v0.2.0");
        let auth = private_auth();

        let res = handle_pre_bump(&payload, &config, Some(&auth), &mock).unwrap();
        assert!(!res.allow);
        assert!(
            res.reason
                .unwrap()
                .contains("already exists on remote project")
        );
    }

    #[test]
    fn allows_bump_when_all_checks_pass() {
        let payload = sample_payload("v0.2.0", false);
        let config = sample_config(Some("group/subgroup/repo"));
        let mock = MockGitLabClient::new().with_tag("v0.1.0");
        let auth = GitLabAuth::JobToken("job-token".to_string());

        let res = handle_pre_bump(&payload, &config, Some(&auth), &mock).unwrap();
        assert!(res.allow);
        assert_eq!(res.reason, None);
    }

    #[test]
    fn pre_publish_allows_existing_remote_tag_and_rejects_bad_auth_or_access() {
        let payload = PrePublishPayload {
            root_dir: ".".to_string(),
            version: "1.3.0".to_string(),
            tag_name: "v1.3.0".to_string(),
            commit_sha: "4f2c1ab8".to_string(),
            dry_run: false,
            package: None,
            channel: Some("stable".to_string()),
        };
        let config = sample_config(Some("group/repo"));
        let auth = private_auth();
        let mock_with_tag = MockGitLabClient::new().with_tag("v1.3.0");

        let allowed = handle_pre_publish(&payload, &config, Some(&auth), &mock_with_tag).unwrap();
        assert!(allowed.allow);
        assert_eq!(allowed.reason, None);

        let missing_auth = handle_pre_publish(&payload, &config, None, &mock_with_tag).unwrap();
        assert!(!missing_auth.allow);
        assert!(
            missing_auth
                .reason
                .unwrap()
                .contains("Missing GitLab token")
        );

        let mut denied_mock = MockGitLabClient::new().with_tag("v1.3.0");
        denied_mock.allow_access = false;
        let denied = handle_pre_publish(&payload, &config, Some(&auth), &denied_mock).unwrap();
        assert!(!denied.allow);
        assert!(
            denied
                .reason
                .unwrap()
                .contains("Project access check failed")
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
        let config = sample_config(Some("group/repo"));
        let auth = private_auth();

        let ok_mock = MockGitLabClient::new();
        assert!(
            handle_pre_promote(&payload, &config, Some(&auth), &ok_mock)
                .unwrap()
                .allow
        );

        let tag_mock = MockGitLabClient::new().with_tag("v1.3.0");
        let rejected = handle_pre_promote(&payload, &config, Some(&auth), &tag_mock).unwrap();
        assert!(!rejected.allow);
        assert!(
            rejected
                .reason
                .unwrap()
                .contains("already exists on remote project")
        );
    }
}
