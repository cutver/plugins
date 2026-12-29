//! Forge capability (`forge.v1`) handlers for GitHub releases and assets.

use crate::assets;
use crate::checksum::sha256_digest;
use crate::client::GitHubClient;
use crate::error::PluginError;
use crate::post_release::{guess_content_type, validate_credentials};
use crate::types::{
    AssetFile, CreateReleaseRequest, MakeLatest, PublishConfig, UpdateReleaseRequest,
    format_release_title,
};
use cutver_pdk::{
    ForgeAssetConflictMode, ForgeSyncNotesRequest, ForgeSyncNotesResponse, ForgeUploadAssetRequest,
    ForgeUploadAssetResponse, ForgeUpsertReleaseRequest, ForgeUpsertReleaseResponse,
};
use std::path::{Path, PathBuf};

/// Creates or updates a GitHub release idempotently for `forge.v1` `upsert_release`.
pub fn handle_upsert_release<C: GitHubClient + ?Sized>(
    req: &ForgeUpsertReleaseRequest,
    config: &PublishConfig,
    token: Option<&str>,
    client: &C,
) -> Result<ForgeUpsertReleaseResponse, PluginError> {
    let repo = validate_credentials(config, token)?;
    let title = req.title.clone().unwrap_or_else(|| {
        format_release_title(&config.title_template, &req.tag_name, &req.version)
    });
    let draft = req.draft.unwrap_or(config.draft);
    let prerelease = req.prerelease;
    let existing = client.find_release_by_tag(&repo, &req.tag_name)?;

    let Some(existing_release) = existing else {
        if req.dry_run {
            return Ok(ForgeUpsertReleaseResponse {
                release_id: None,
                release_url: None,
                created: true,
                changed: true,
                dry_run: true,
            });
        }
        let target_commitish = Some(req.commit_sha.clone())
            .filter(|sha| !sha.is_empty())
            .or_else(|| config.target_commitish.clone());
        let make_latest = if prerelease {
            Some(MakeLatest::False)
        } else {
            config.make_latest
        };
        let create_req = CreateReleaseRequest {
            tag_name: req.tag_name.clone(),
            target_commitish,
            name: title,
            body: req.notes.clone().unwrap_or_default(),
            draft,
            prerelease,
            make_latest,
            generate_release_notes: false,
            discussion_category_name: config.discussion_category_name.clone(),
        };
        let created = client.create_release(&repo, &create_req)?;
        return Ok(ForgeUpsertReleaseResponse {
            release_id: Some(created.id.to_string()),
            release_url: Some(created.html_url),
            created: true,
            changed: true,
            dry_run: false,
        });
    };

    let title_changed = existing_release.name.as_deref() != Some(title.as_str());
    let draft_changed = existing_release.draft != draft;
    let prerelease_changed = existing_release.prerelease != prerelease;
    let notes_changed = req.notes.as_deref().is_some_and(|notes| {
        normalize_lf(existing_release.body.as_deref().unwrap_or("")) != normalize_lf(notes)
    });
    let changed = title_changed || draft_changed || prerelease_changed || notes_changed;

    if !changed || req.dry_run {
        return Ok(ForgeUpsertReleaseResponse {
            release_id: Some(existing_release.id.to_string()),
            release_url: Some(existing_release.html_url),
            created: false,
            changed,
            dry_run: req.dry_run,
        });
    }

    let update_req = UpdateReleaseRequest {
        name: title_changed.then_some(title),
        body: if notes_changed {
            req.notes.clone()
        } else {
            None
        },
        draft: draft_changed.then_some(draft),
        prerelease: prerelease_changed.then_some(prerelease),
        ..Default::default()
    };
    let updated = client.update_release(&repo, existing_release.id, &update_req)?;
    Ok(ForgeUpsertReleaseResponse {
        release_id: Some(updated.id.to_string()),
        release_url: Some(updated.html_url),
        created: false,
        changed: true,
        dry_run: false,
    })
}

/// Synchronizes release notes onto an existing GitHub release for `forge.v1` `sync_notes`.
pub fn handle_sync_notes<C: GitHubClient + ?Sized>(
    req: &ForgeSyncNotesRequest,
    config: &PublishConfig,
    token: Option<&str>,
    client: &C,
) -> Result<ForgeSyncNotesResponse, PluginError> {
    let repo = validate_credentials(config, token)?;
    let existing = client
        .find_release_by_tag(&repo, &req.tag_name)?
        .ok_or_else(|| PluginError::ReleaseNotFound {
            tag: req.tag_name.clone(),
            repo: repo.as_slug(),
        })?;

    let changed = normalize_lf(existing.body.as_deref().unwrap_or("")) != normalize_lf(&req.notes);
    if !changed || req.dry_run {
        return Ok(ForgeSyncNotesResponse {
            release_id: Some(existing.id.to_string()),
            release_url: Some(existing.html_url),
            changed,
            dry_run: req.dry_run,
        });
    }

    let updated = client.update_release(
        &repo,
        existing.id,
        &UpdateReleaseRequest {
            body: Some(req.notes.clone()),
            ..Default::default()
        },
    )?;
    Ok(ForgeSyncNotesResponse {
        release_id: Some(updated.id.to_string()),
        release_url: Some(updated.html_url),
        changed: true,
        dry_run: false,
    })
}

/// Uploads a single verified asset to an existing GitHub release for `forge.v1` `upload_asset`.
pub fn handle_upload_asset<C: GitHubClient + ?Sized, R>(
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
    let normalized_path = assets::normalize_pattern(&req.path)?;
    let resolved_path = resolve_asset_path(&req.root_dir, &normalized_path);

    let bytes = read_file(&resolved_path).map_err(|err| PluginError::AssetRead {
        path: resolved_path.display().to_string(),
        reason: err.to_string(),
    })?;

    let expected_sha = req.sha256.trim().to_ascii_lowercase();
    if !expected_sha.is_empty() {
        let actual_sha = sha256_digest(&bytes);
        if actual_sha != expected_sha {
            return Err(PluginError::AssetChecksumMismatch {
                path: resolved_path.display().to_string(),
                expected: expected_sha,
                actual: actual_sha,
            });
        }
    }

    let release = client
        .find_release_by_tag(&repo, &req.tag_name)?
        .ok_or_else(|| PluginError::ReleaseNotFound {
            tag: req.tag_name.clone(),
            repo: repo.as_slug(),
        })?;

    let existing_asset = release.assets.iter().find(|asset| asset.name == req.name);
    if let Some(asset) = existing_asset
        && req.mode == ForgeAssetConflictMode::Skip
    {
        return Ok(ForgeUploadAssetResponse {
            asset_id: Some(asset.id.to_string()),
            asset_url: asset.browser_download_url.clone(),
            uploaded: false,
            skipped: true,
            dry_run: req.dry_run,
        });
    }

    if req.dry_run {
        return Ok(ForgeUploadAssetResponse {
            asset_id: existing_asset.map(|asset| asset.id.to_string()),
            asset_url: existing_asset.and_then(|asset| asset.browser_download_url.clone()),
            uploaded: false,
            skipped: false,
            dry_run: true,
        });
    }

    if let Some(asset) = existing_asset
        && req.mode == ForgeAssetConflictMode::Replace
    {
        client.delete_asset(&repo, asset.id)?;
    }

    let asset_file = AssetFile {
        path: resolved_path.display().to_string(),
        filename: req.name.clone(),
        content_type: guess_content_type(&req.name).to_string(),
        bytes,
    };
    let uploaded = client.upload_asset_returning(&release.upload_url, &asset_file)?;
    Ok(ForgeUploadAssetResponse {
        asset_id: Some(uploaded.id.to_string()),
        asset_url: uploaded.browser_download_url,
        uploaded: true,
        skipped: false,
        dry_run: false,
    })
}

fn resolve_asset_path(root_dir: &str, normalized_path: &str) -> PathBuf {
    let candidate = PathBuf::from(normalized_path);
    if candidate.is_absolute() {
        candidate
    } else {
        Path::new(root_dir).join(candidate)
    }
}

fn normalize_lf(value: &str) -> String {
    value.replace("\r\n", "\n")
}

#[cfg(test)]
mod tests;
