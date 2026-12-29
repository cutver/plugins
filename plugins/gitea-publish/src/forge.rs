//! `forge.v1` capability handlers (`upsert_release`, `sync_notes`, `upload_asset`).

use crate::assets;
use crate::checksum::sha256_digest;
use crate::client::GiteaClient;
use crate::error::PluginError;
use crate::post_release::{guess_content_type, validate_credentials};
use crate::types::{
    AssetFile, CreateReleaseRequest, PublishConfig, ReleaseResponse, Repository,
    UpdateReleaseRequest, format_release_title, normalize_newlines, opt_non_empty,
};
use cutver_pdk::{
    ForgeAssetConflictMode, ForgeSyncNotesRequest, ForgeSyncNotesResponse, ForgeUploadAssetRequest,
    ForgeUploadAssetResponse, ForgeUpsertReleaseRequest, ForgeUpsertReleaseResponse,
};
use std::path::Path;

/// Creates or updates a release for `req.tag_name` idempotently.
pub fn handle_upsert_release<C: GiteaClient + ?Sized>(
    req: &ForgeUpsertReleaseRequest,
    config: &PublishConfig,
    token: Option<&str>,
    client: &C,
) -> Result<ForgeUpsertReleaseResponse, PluginError> {
    let repo = validate_credentials(config, token)?;
    let desired_name = resolve_title(req, config);
    let desired_draft = req.draft.unwrap_or(config.draft);
    let desired_prerelease = req.prerelease;

    let desired = DesiredReleaseState {
        name: &desired_name,
        notes: req.notes.as_deref(),
        draft: desired_draft,
        prerelease: desired_prerelease,
    };

    if let Some(existing) = client.find_release_by_tag(&repo, &req.tag_name)? {
        return update_existing_release(client, &repo, &existing, &desired, req.dry_run);
    }

    if req.dry_run {
        return Ok(ForgeUpsertReleaseResponse {
            release_id: None,
            release_url: None,
            created: false,
            changed: true,
            dry_run: true,
        });
    }

    let create_req = CreateReleaseRequest {
        tag_name: req.tag_name.clone(),
        target_commitish: opt_non_empty(req.commit_sha.trim())
            .or_else(|| config.target_commitish.clone()),
        name: desired_name.clone(),
        body: req.notes.clone().unwrap_or_default(),
        draft: desired_draft,
        prerelease: desired_prerelease,
    };

    match client.create_release(&repo, &create_req) {
        Ok(created) => Ok(ForgeUpsertReleaseResponse {
            release_id: Some(created.id.to_string()),
            release_url: opt_non_empty(&created.html_url),
            created: true,
            changed: true,
            dry_run: false,
        }),
        Err(
            err @ PluginError::GiteaApi {
                status: 409 | 422, ..
            },
        ) => {
            let Some(existing) = client.find_release_by_tag(&repo, &req.tag_name)? else {
                return Err(err);
            };
            update_existing_release(client, &repo, &existing, &desired, false)
        }
        Err(err) => Err(err),
    }
}

/// Synchronizes release notes body with normalized LF diffing.
pub fn handle_sync_notes<C: GiteaClient + ?Sized>(
    req: &ForgeSyncNotesRequest,
    config: &PublishConfig,
    token: Option<&str>,
    client: &C,
) -> Result<ForgeSyncNotesResponse, PluginError> {
    let repo = validate_credentials(config, token)?;
    let Some(existing) = client.find_release_by_tag(&repo, &req.tag_name)? else {
        return Err(PluginError::ReleaseNotFound {
            tag: req.tag_name.clone(),
        });
    };

    let changed = normalize_newlines(&existing.body) != normalize_newlines(&req.notes);
    if !changed || req.dry_run {
        return Ok(ForgeSyncNotesResponse {
            release_id: Some(existing.id.to_string()),
            release_url: opt_non_empty(&existing.html_url),
            changed,
            dry_run: req.dry_run,
        });
    }

    let update_req = UpdateReleaseRequest {
        body: Some(req.notes.clone()),
        ..Default::default()
    };
    let updated = client.update_release(&repo, existing.id, &update_req)?;
    Ok(ForgeSyncNotesResponse {
        release_id: Some(updated.id.to_string()),
        release_url: opt_non_empty(&updated.html_url),
        changed: true,
        dry_run: false,
    })
}

/// Uploads a single release asset with traversal checks, SHA-256 verification, and conflict mode.
pub fn handle_upload_asset<C: GiteaClient + ?Sized, R>(
    req: &ForgeUploadAssetRequest,
    config: &PublishConfig,
    token: Option<&str>,
    client: &C,
    read_file: R,
) -> Result<ForgeUploadAssetResponse, PluginError>
where
    R: Fn(&Path) -> Result<Vec<u8>, std::io::Error>,
{
    let repo = validate_credentials(config, token)?;
    let asset_path = assets::resolve_single_asset_path(&req.root_dir, &req.path)?;
    validate_asset_name(&req.name)?;

    let bytes = read_file(&asset_path).map_err(|err| PluginError::AssetRead {
        path: asset_path.display().to_string(),
        reason: err.to_string(),
    })?;
    verify_sha256(&req.name, &req.sha256, &bytes)?;

    let Some(release) = client.find_release_by_tag(&repo, &req.tag_name)? else {
        return Err(PluginError::ReleaseNotFound {
            tag: req.tag_name.clone(),
        });
    };

    let existing = release.assets.iter().find(|asset| asset.name == req.name);
    if let Some(asset) = existing
        && req.mode == ForgeAssetConflictMode::Skip
    {
        return Ok(ForgeUploadAssetResponse {
            asset_id: Some(asset.id.to_string()),
            asset_url: opt_non_empty(&asset.browser_download_url),
            uploaded: false,
            skipped: true,
            dry_run: req.dry_run,
        });
    }

    if req.dry_run {
        return Ok(ForgeUploadAssetResponse {
            asset_id: existing.map(|asset| asset.id.to_string()),
            asset_url: existing.and_then(|asset| opt_non_empty(&asset.browser_download_url)),
            uploaded: false,
            skipped: false,
            dry_run: true,
        });
    }

    if let Some(asset) = existing
        && req.mode == ForgeAssetConflictMode::Replace
    {
        client.delete_asset(&repo, release.id, asset.id)?;
    }

    let asset_file = AssetFile {
        path: asset_path.display().to_string(),
        filename: req.name.clone(),
        content_type: guess_content_type(&req.name).to_string(),
        bytes,
    };
    let uploaded = client.upload_asset(&repo, release.id, &asset_file)?;
    Ok(ForgeUploadAssetResponse {
        asset_id: Some(uploaded.id.to_string()),
        asset_url: opt_non_empty(&uploaded.browser_download_url),
        uploaded: true,
        skipped: false,
        dry_run: false,
    })
}

fn resolve_title(req: &ForgeUpsertReleaseRequest, config: &PublishConfig) -> String {
    match req.title.as_deref().map(str::trim) {
        Some(title) if !title.is_empty() => title.to_string(),
        _ => format_release_title(&config.title_template, &req.tag_name, &req.version),
    }
}

struct DesiredReleaseState<'a> {
    name: &'a str,
    notes: Option<&'a str>,
    draft: bool,
    prerelease: bool,
}

fn update_existing_release<C: GiteaClient + ?Sized>(
    client: &C,
    repo: &Repository,
    existing: &ReleaseResponse,
    desired: &DesiredReleaseState<'_>,
    dry_run: bool,
) -> Result<ForgeUpsertReleaseResponse, PluginError> {
    let mut update = UpdateReleaseRequest::default();
    let mut changed = false;

    if existing.name != desired.name {
        update.name = Some(desired.name.to_string());
        changed = true;
    }
    if existing.draft != desired.draft {
        update.draft = Some(desired.draft);
        changed = true;
    }
    if existing.prerelease != desired.prerelease {
        update.prerelease = Some(desired.prerelease);
        changed = true;
    }
    if let Some(notes) = desired.notes
        && normalize_newlines(&existing.body) != normalize_newlines(notes)
    {
        update.body = Some(notes.to_string());
        changed = true;
    }

    if !changed || dry_run {
        return Ok(ForgeUpsertReleaseResponse {
            release_id: Some(existing.id.to_string()),
            release_url: opt_non_empty(&existing.html_url),
            created: false,
            changed,
            dry_run,
        });
    }

    let updated = client.update_release(repo, existing.id, &update)?;
    Ok(ForgeUpsertReleaseResponse {
        release_id: Some(updated.id.to_string()),
        release_url: opt_non_empty(&updated.html_url),
        created: false,
        changed: true,
        dry_run: false,
    })
}

fn validate_asset_name(name: &str) -> Result<(), PluginError> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed == "."
        || trimmed == ".."
    {
        return Err(PluginError::AssetGlobInvalid {
            pattern: name.to_string(),
            reason: "asset name must be a single non-empty filename without path separators",
        });
    }
    Ok(())
}

fn verify_sha256(name: &str, expected: &str, bytes: &[u8]) -> Result<(), PluginError> {
    let expected_trimmed = expected.trim();
    if expected_trimmed.is_empty() {
        return Ok(());
    }
    let actual = sha256_digest(bytes);
    if actual != expected_trimmed.to_ascii_lowercase() {
        return Err(PluginError::ChecksumMismatch {
            name: name.to_string(),
            expected: expected_trimmed.to_string(),
            actual,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests;
