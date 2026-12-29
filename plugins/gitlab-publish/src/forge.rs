//! `forge.v1` capability handlers for GitLab releases and Generic Package assets.

use crate::assets::validate_asset_path;
use crate::checksum::sha256_digest;
use crate::client::GitLabClient;
use crate::error::PluginError;
use crate::http_contract::{derive_package_version, normalize_line_endings};
use crate::post_release::{guess_content_type, validate_credentials};
use crate::types::{
    AssetFile, CreateReleaseRequest, GitLabAuth, ProjectRef, PublishConfig, ReleaseLink,
    ReleaseResponse, UpdateReleaseRequest, format_release_title,
};
use cutver_pdk::{
    ForgeAssetConflictMode, ForgeSyncNotesRequest, ForgeSyncNotesResponse, ForgeUploadAssetRequest,
    ForgeUploadAssetResponse, ForgeUpsertReleaseRequest, ForgeUpsertReleaseResponse,
};
use std::path::{Path, PathBuf};

/// Creates or updates a GitLab release idempotently (`forge.v1` `upsert_release`).
///
/// GitLab Releases do not expose `draft` or `prerelease` flags on the REST API,
/// so drift detection compares the release title (`name`) and LF-normalized
/// `description` (when `req.notes` is provided).
pub fn handle_upsert_release<C: GitLabClient + ?Sized>(
    req: &ForgeUpsertReleaseRequest,
    config: &PublishConfig,
    auth: Option<&GitLabAuth>,
    client: &C,
) -> Result<ForgeUpsertReleaseResponse, PluginError> {
    let project = validate_credentials(config, auth)?;
    let desired_title = req
        .title
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            format_release_title(&config.title_template, &req.tag_name, &req.version)
        });

    match client.find_release_by_tag(&project, &req.tag_name)? {
        Some(existing) => {
            reconcile_existing_release(client, &project, existing, req, desired_title)
        }
        None => create_missing_release(client, &project, config, req, desired_title),
    }
}

fn create_missing_release<C: GitLabClient + ?Sized>(
    client: &C,
    project: &ProjectRef,
    config: &PublishConfig,
    req: &ForgeUpsertReleaseRequest,
    desired_title: String,
) -> Result<ForgeUpsertReleaseResponse, PluginError> {
    if req.dry_run {
        return Ok(ForgeUpsertReleaseResponse {
            release_id: None,
            release_url: None,
            created: false,
            changed: true,
            dry_run: true,
        });
    }

    let git_ref = config
        .ref_name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| {
            let sha = req.commit_sha.trim();
            (!sha.is_empty()).then(|| sha.to_string())
        });

    let create_req = CreateReleaseRequest {
        tag_name: req.tag_name.clone(),
        name: desired_title.clone(),
        description: req.notes.clone().unwrap_or_default(),
        git_ref,
        milestones: config.milestones.clone(),
    };

    match client.create_release(project, &create_req) {
        Ok(created) => Ok(ForgeUpsertReleaseResponse {
            release_url: created.self_url().map(str::to_string),
            release_id: Some(created.tag_name),
            created: true,
            changed: true,
            dry_run: false,
        }),
        Err(err @ PluginError::GitLabApi { status: 409, .. }) => {
            match client.find_release_by_tag(project, &req.tag_name)? {
                Some(existing) => {
                    reconcile_existing_release(client, project, existing, req, desired_title)
                }
                None => Err(err),
            }
        }
        Err(err) => Err(err),
    }
}

fn reconcile_existing_release<C: GitLabClient + ?Sized>(
    client: &C,
    project: &ProjectRef,
    existing: ReleaseResponse,
    req: &ForgeUpsertReleaseRequest,
    desired_title: String,
) -> Result<ForgeUpsertReleaseResponse, PluginError> {
    let title_changed = existing.name.as_deref() != Some(desired_title.as_str());
    let notes_changed = req.notes.as_deref().is_some_and(|desired| {
        normalize_line_endings(existing.description.as_deref().unwrap_or(""))
            != normalize_line_endings(desired)
    });
    let changed = title_changed || notes_changed;

    if !changed || req.dry_run {
        return Ok(ForgeUpsertReleaseResponse {
            release_url: existing.self_url().map(str::to_string),
            release_id: Some(existing.tag_name),
            created: false,
            changed,
            dry_run: req.dry_run,
        });
    }

    let update_req = UpdateReleaseRequest {
        name: title_changed.then_some(desired_title),
        description: notes_changed.then(|| req.notes.clone()).flatten(),
        milestones: Vec::new(),
    };
    let updated = client.update_release(project, &req.tag_name, &update_req)?;
    Ok(ForgeUpsertReleaseResponse {
        release_url: updated.self_url().map(str::to_string),
        release_id: Some(updated.tag_name),
        created: false,
        changed: true,
        dry_run: false,
    })
}

/// Synchronizes rendered release notes onto an existing GitLab release (`forge.v1` `sync_notes`).
pub fn handle_sync_notes<C: GitLabClient + ?Sized>(
    req: &ForgeSyncNotesRequest,
    config: &PublishConfig,
    auth: Option<&GitLabAuth>,
    client: &C,
) -> Result<ForgeSyncNotesResponse, PluginError> {
    let project = validate_credentials(config, auth)?;
    let Some(existing) = client.find_release_by_tag(&project, &req.tag_name)? else {
        return Err(PluginError::ReleaseNotFound {
            tag: req.tag_name.clone(),
        });
    };

    let current_notes = normalize_line_endings(existing.description.as_deref().unwrap_or(""));
    let desired_notes = normalize_line_endings(&req.notes);
    let changed = current_notes != desired_notes;

    if !changed || req.dry_run {
        return Ok(ForgeSyncNotesResponse {
            release_url: existing.self_url().map(str::to_string),
            release_id: Some(existing.tag_name),
            changed,
            dry_run: req.dry_run,
        });
    }

    let update_req = UpdateReleaseRequest {
        name: None,
        description: Some(req.notes.clone()),
        milestones: Vec::new(),
    };
    let updated = client.update_release(&project, &req.tag_name, &update_req)?;
    Ok(ForgeSyncNotesResponse {
        release_url: updated.self_url().map(str::to_string),
        release_id: Some(updated.tag_name),
        changed: true,
        dry_run: false,
    })
}

/// Uploads a single release asset via the Generic Package Registry and links it to a release
/// (`forge.v1` `upload_asset`).
pub fn handle_upload_asset<C: GitLabClient + ?Sized, R>(
    req: &ForgeUploadAssetRequest,
    config: &PublishConfig,
    auth: Option<&GitLabAuth>,
    client: &C,
    read_file: R,
) -> Result<ForgeUploadAssetResponse, PluginError>
where
    R: Fn(&Path) -> Result<Vec<u8>, std::io::Error>,
{
    let project = validate_credentials(config, auth)?;
    let normalized_path = validate_asset_path(&req.path)?;
    validate_asset_name(&req.name)?;

    let resolved_path = resolve_asset_file_path(&req.root_dir, &normalized_path);
    let bytes = read_file(&resolved_path).map_err(|err| PluginError::AssetRead {
        path: resolved_path.display().to_string(),
        reason: err.to_string(),
    })?;

    verify_expected_sha256(&req.name, &req.sha256, &bytes)?;

    let Some(release) = client.find_release_by_tag(&project, &req.tag_name)? else {
        return Err(PluginError::ReleaseNotFound {
            tag: req.tag_name.clone(),
        });
    };

    let existing_link = release.find_link(&req.name);
    if let Some(link) = existing_link
        && req.mode == ForgeAssetConflictMode::Skip
    {
        return Ok(ForgeUploadAssetResponse {
            asset_id: Some(link.id.to_string()),
            asset_url: link_url(link),
            uploaded: false,
            skipped: true,
            dry_run: req.dry_run,
        });
    }

    if req.dry_run {
        return Ok(ForgeUploadAssetResponse {
            asset_id: existing_link.map(|link| link.id.to_string()),
            asset_url: existing_link.and_then(link_url),
            uploaded: false,
            skipped: false,
            dry_run: true,
        });
    }

    if let Some(link) = existing_link {
        client.delete_asset_link(&project, &req.tag_name, link.id)?;
    }

    let package_version = derive_package_version(&req.tag_name);
    let asset = AssetFile {
        path: resolved_path.display().to_string(),
        filename: req.name.clone(),
        bytes,
        content_type: guess_content_type(&req.name).to_string(),
    };
    let uploaded_url =
        client.upload_generic_package(&project, &config.package_name, &package_version, &asset)?;
    let created_link =
        client.create_asset_link(&project, &req.tag_name, &req.name, &uploaded_url)?;

    Ok(ForgeUploadAssetResponse {
        asset_id: Some(created_link.id.to_string()),
        asset_url: link_url(&created_link),
        uploaded: true,
        skipped: false,
        dry_run: false,
    })
}

fn validate_asset_name(name: &str) -> Result<(), PluginError> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains('/')
        || trimmed.contains('\\')
    {
        return Err(PluginError::AssetGlobInvalid {
            pattern: name.to_string(),
            reason: "asset name must be a single non-empty filename without path separators",
        });
    }
    Ok(())
}

fn resolve_asset_file_path(root_dir: &str, normalized_path: &str) -> PathBuf {
    let candidate = PathBuf::from(normalized_path);
    if candidate.is_absolute() {
        return candidate;
    }
    Path::new(root_dir).join(normalized_path)
}

fn verify_expected_sha256(name: &str, expected: &str, bytes: &[u8]) -> Result<(), PluginError> {
    let expected_trimmed = expected.trim();
    if expected_trimmed.is_empty() {
        return Ok(());
    }
    let actual = sha256_digest(bytes);
    if actual != expected_trimmed {
        return Err(PluginError::AssetChecksumMismatch {
            name: name.to_string(),
            expected: expected_trimmed.to_string(),
            actual,
        });
    }
    Ok(())
}

fn link_url(link: &ReleaseLink) -> Option<String> {
    link.direct_asset_url
        .clone()
        .or_else(|| Some(link.url.clone()))
}

#[cfg(test)]
mod tests;
