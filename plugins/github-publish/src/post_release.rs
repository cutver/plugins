//! Post-release execution engine (`on_post_release` lifecycle event).

use crate::assets::{self, AssetEntry};
use crate::checksum::{generate_checksums_file, sha256_digest};
use crate::client::GitHubClient;
use crate::error::PluginError;
use crate::types::{
    AssetFile, CreateReleaseRequest, MakeLatest, PublishConfig, ReleaseResponse, Repository,
    format_release_title, is_prerelease,
};
use cutver_pdk::PostReleasePayload;
use std::collections::HashSet;
use std::path::Path;

const CONTENT_TYPES: &[(&str, &str)] = &[
    (".tar.gz", "application/gzip"),
    (".tgz", "application/gzip"),
    (".zip", "application/zip"),
    (".wasm", "application/wasm"),
    (".json", "application/json"),
    (".txt", "text/plain; charset=utf-8"),
    (".md", "text/plain; charset=utf-8"),
    (".sha256", "text/plain; charset=utf-8"),
    (".sha512", "text/plain; charset=utf-8"),
];

/// Resolves the MIME content-type string for a given filename.
pub fn guess_content_type(filename: &str) -> &'static str {
    let lower = filename.to_lowercase();
    CONTENT_TYPES
        .iter()
        .find(|(suffix, _)| lower.ends_with(suffix))
        .map_or("application/octet-stream", |(_, mime)| *mime)
}

/// Executes post-release GitHub publishing using the default directory lister.
pub fn handle_post_release<C: GitHubClient + ?Sized, R>(
    payload: &PostReleasePayload,
    config: &PublishConfig,
    token: Option<&str>,
    client: &C,
    read_file: R,
) -> Result<Option<ReleaseResponse>, PluginError>
where
    R: Fn(&Path) -> Result<Vec<u8>, std::io::Error>,
{
    handle_post_release_with_fs(
        payload,
        config,
        token,
        client,
        read_file,
        assets::list_directory_entries,
    )
}

/// Executes post-release GitHub publishing with injectable file and directory ports.
pub fn handle_post_release_with_fs<C: GitHubClient + ?Sized, R, L>(
    payload: &PostReleasePayload,
    config: &PublishConfig,
    token: Option<&str>,
    client: &C,
    read_file: R,
    list_dir: L,
) -> Result<Option<ReleaseResponse>, PluginError>
where
    R: Fn(&Path) -> Result<Vec<u8>, std::io::Error>,
    L: Fn(&Path) -> Result<Vec<AssetEntry>, std::io::Error>,
{
    let repo = validate_credentials(config, token)?;
    if payload.dry_run {
        return Ok(None);
    }

    let (body, generate_notes) = resolve_release_body(payload, config)?;
    let prerelease = config
        .prerelease
        .unwrap_or_else(|| is_prerelease(&payload.version));
    let release_req = CreateReleaseRequest {
        tag_name: payload.tag_name.clone(),
        target_commitish: config.target_commitish.clone(),
        name: format_release_title(&config.title_template, &payload.tag_name, &payload.version),
        body,
        draft: config.draft,
        prerelease,
        make_latest: resolve_make_latest(config, prerelease),
        generate_release_notes: generate_notes,
        discussion_category_name: config.discussion_category_name.clone(),
    };

    let release_res = ensure_release(client, &repo, &release_req)?;
    let existing_assets: HashSet<&str> = release_res
        .assets
        .iter()
        .map(|asset| asset.name.as_str())
        .collect();
    let asset_paths = assets::resolve_asset_paths(&payload.root_dir, &config.assets, &list_dir)?;
    let checksum_entries = upload_missing_assets(
        &asset_paths,
        &existing_assets,
        &read_file,
        client,
        &release_res,
    )?;
    upload_missing_checksums(
        config,
        &checksum_entries,
        &existing_assets,
        client,
        &release_res,
    )?;
    Ok(Some(release_res))
}

fn ensure_release<C: GitHubClient + ?Sized>(
    client: &C,
    repo: &Repository,
    req: &CreateReleaseRequest,
) -> Result<ReleaseResponse, PluginError> {
    if req.draft
        && let Some(existing) = client.find_release_by_tag(repo, &req.tag_name)?
    {
        return Ok(existing);
    }
    match client.create_release(repo, req) {
        Ok(created) => Ok(created),
        Err(err @ PluginError::GitHubApi { status: 422, .. }) => {
            match client.find_release_by_tag(repo, &req.tag_name)? {
                Some(existing) => Ok(existing),
                None => Err(err),
            }
        }
        Err(err) => Err(err),
    }
}

pub(crate) fn validate_credentials(
    config: &PublishConfig,
    token: Option<&str>,
) -> Result<Repository, PluginError> {
    let has_token = token.is_some_and(|value| !value.trim().is_empty());
    if !has_token {
        return Err(PluginError::MissingToken);
    }
    let Some(repo_slug) = config
        .repository
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Err(PluginError::MissingRepository);
    };
    Repository::parse(repo_slug)
}

fn resolve_release_body(
    payload: &PostReleasePayload,
    config: &PublishConfig,
) -> Result<(String, bool), PluginError> {
    match payload.notes.as_deref().map(str::trim) {
        Some(notes) if !notes.is_empty() => Ok((notes.to_string(), false)),
        _ if config.generate_release_notes => Ok((String::new(), true)),
        _ => Err(PluginError::MissingReleaseNotes),
    }
}

fn resolve_make_latest(config: &PublishConfig, prerelease: bool) -> Option<MakeLatest> {
    if config.make_latest.is_some() {
        return config.make_latest;
    }
    if prerelease {
        return Some(MakeLatest::False);
    }
    None
}

fn upload_missing_assets<C: GitHubClient + ?Sized, R>(
    asset_paths: &[std::path::PathBuf],
    existing_assets: &HashSet<&str>,
    read_file: &R,
    client: &C,
    release_res: &ReleaseResponse,
) -> Result<Vec<(String, String)>, PluginError>
where
    R: Fn(&Path) -> Result<Vec<u8>, std::io::Error>,
{
    let mut checksum_entries = Vec::with_capacity(asset_paths.len());
    for asset_path in asset_paths {
        let bytes = read_file(asset_path).map_err(|err| PluginError::AssetRead {
            path: asset_path.display().to_string(),
            reason: err.to_string(),
        })?;
        let filename = asset_path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| PluginError::AssetRead {
                path: asset_path.display().to_string(),
                reason: "asset path has no valid UTF-8 filename".to_string(),
            })?
            .to_string();
        checksum_entries.push((filename.clone(), sha256_digest(&bytes)));
        if existing_assets.contains(filename.as_str()) {
            continue;
        }
        let asset_file = AssetFile {
            path: asset_path.display().to_string(),
            content_type: guess_content_type(&filename).to_string(),
            filename,
            bytes,
        };
        client.upload_asset(&release_res.upload_url, &asset_file)?;
    }
    Ok(checksum_entries)
}

fn upload_missing_checksums<C: GitHubClient + ?Sized>(
    config: &PublishConfig,
    checksum_entries: &[(String, String)],
    existing_assets: &HashSet<&str>,
    client: &C,
    release_res: &ReleaseResponse,
) -> Result<(), PluginError> {
    let should_upload = config.checksums.unwrap_or(!checksum_entries.is_empty());
    if !should_upload || checksum_entries.is_empty() || existing_assets.contains("checksums.txt") {
        return Ok(());
    }
    let refs: Vec<(&str, &str)> = checksum_entries
        .iter()
        .map(|(name, hash)| (name.as_str(), hash.as_str()))
        .collect();
    let checksum_asset = AssetFile {
        path: "checksums.txt".to_string(),
        filename: "checksums.txt".to_string(),
        content_type: "text/plain; charset=utf-8".to_string(),
        bytes: generate_checksums_file(&refs).into_bytes(),
    };
    client.upload_asset(&release_res.upload_url, &checksum_asset)
}

#[cfg(test)]
mod tests;
