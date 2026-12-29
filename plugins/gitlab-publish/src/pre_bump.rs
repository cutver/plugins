//! Pre-bump validation handler (`on_pre_bump` lifecycle event).

use crate::client::GitLabClient;
use crate::error::PluginError;
use crate::types::{GitLabAuth, ProjectRef, PublishConfig};
use cutver_pdk::{PreBumpPayload, PreBumpResponse};

/// Validates GitLab credentials, project access, and tag uniqueness before file mutations.
pub fn handle_pre_bump<C: GitLabClient + ?Sized>(
    payload: &PreBumpPayload,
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

    match client.tag_exists(&project, &payload.tag_name) {
        Ok(true) => Ok(PreBumpResponse {
            allow: false,
            reason: Some(format!(
                "Release tag `{}` already exists on remote project `{}`; bump aborted to prevent collision",
                payload.tag_name,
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
                "Failed to verify remote tag `{}` in `{}`: {err}",
                payload.tag_name,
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
}
