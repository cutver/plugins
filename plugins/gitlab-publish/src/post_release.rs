//! Post-release execution engine (`on_post_release` lifecycle event).

use crate::assets::{self, AssetEntry};
use crate::checksum::{generate_checksums_file, sha256_digest};
use crate::client::GitLabClient;
use crate::error::PluginError;
use crate::http_contract::derive_package_version;
use crate::types::{
    AssetFile, CreateReleaseRequest, GitLabAuth, ProjectRef, PublishConfig, ReleaseResponse,
    format_release_title,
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

/// Validates authentication and project configuration shared by lifecycle and forge handlers.
pub(crate) fn validate_credentials(
    config: &PublishConfig,
    auth: Option<&GitLabAuth>,
) -> Result<ProjectRef, PluginError> {
    if auth.is_none() {
        return Err(PluginError::MissingToken);
    }
    let Some(project_raw) = config
        .project
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return Err(PluginError::MissingProject);
    };
    ProjectRef::parse(project_raw)
}

/// Executes post-release GitLab publishing using the default directory lister.
pub fn handle_post_release<C: GitLabClient + ?Sized, R>(
    payload: &PostReleasePayload,
    config: &PublishConfig,
    auth: Option<&GitLabAuth>,
    client: &C,
    read_file: R,
) -> Result<Option<ReleaseResponse>, PluginError>
where
    R: Fn(&Path) -> Result<Vec<u8>, std::io::Error>,
{
    handle_post_release_with_fs(
        payload,
        config,
        auth,
        client,
        read_file,
        assets::list_directory_entries,
    )
}

/// Executes post-release GitLab publishing with injectable file and directory ports.
pub fn handle_post_release_with_fs<C: GitLabClient + ?Sized, R, L>(
    payload: &PostReleasePayload,
    config: &PublishConfig,
    auth: Option<&GitLabAuth>,
    client: &C,
    read_file: R,
    list_dir: L,
) -> Result<Option<ReleaseResponse>, PluginError>
where
    R: Fn(&Path) -> Result<Vec<u8>, std::io::Error>,
    L: Fn(&Path) -> Result<Vec<AssetEntry>, std::io::Error>,
{
    let project = validate_credentials(config, auth)?;
    if payload.dry_run {
        return Ok(None);
    }

    let description = resolve_release_body(payload)?;
    let git_ref = config
        .ref_name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| {
            let sha = payload.commit_sha.trim();
            (!sha.is_empty()).then(|| sha.to_string())
        });

    let release_req = CreateReleaseRequest {
        tag_name: payload.tag_name.clone(),
        name: format_release_title(&config.title_template, &payload.tag_name, &payload.version),
        description,
        git_ref,
        milestones: config.milestones.clone(),
    };

    let mut release_res = ensure_release(client, &project, &release_req)?;
    let existing_links: HashSet<String> = release_res
        .assets
        .links
        .iter()
        .map(|link| link.name.clone())
        .collect();

    let asset_paths = assets::resolve_asset_paths(&payload.root_dir, &config.assets, &list_dir)?;
    let package_version = derive_package_version(&payload.tag_name);

    let upload_ctx = UploadContext {
        project: &project,
        package_name: &config.package_name,
        package_version: &package_version,
        existing_links: &existing_links,
    };

    let checksum_entries = upload_missing_assets(
        &asset_paths,
        &upload_ctx,
        &read_file,
        client,
        &mut release_res,
    )?;

    upload_missing_checksums(
        config,
        &checksum_entries,
        &upload_ctx,
        client,
        &mut release_res,
    )?;

    Ok(Some(release_res))
}

struct UploadContext<'a> {
    project: &'a ProjectRef,
    package_name: &'a str,
    package_version: &'a str,
    existing_links: &'a HashSet<String>,
}

fn ensure_release<C: GitLabClient + ?Sized>(
    client: &C,
    project: &ProjectRef,
    req: &CreateReleaseRequest,
) -> Result<ReleaseResponse, PluginError> {
    match client.create_release(project, req) {
        Ok(created) => Ok(created),
        Err(err @ PluginError::GitLabApi { status: 409, .. }) => {
            match client.find_release_by_tag(project, &req.tag_name)? {
                Some(existing) => Ok(existing),
                None => Err(err),
            }
        }
        Err(err) => Err(err),
    }
}

fn resolve_release_body(payload: &PostReleasePayload) -> Result<String, PluginError> {
    match payload.notes.as_deref().map(str::trim) {
        Some(notes) if !notes.is_empty() => Ok(notes.to_string()),
        _ => Err(PluginError::MissingReleaseNotes),
    }
}

fn upload_missing_assets<C: GitLabClient + ?Sized, R>(
    asset_paths: &[std::path::PathBuf],
    ctx: &UploadContext<'_>,
    read_file: &R,
    client: &C,
    release_res: &mut ReleaseResponse,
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
        if ctx.existing_links.contains(&filename) {
            continue;
        }
        let asset_file = AssetFile {
            path: asset_path.display().to_string(),
            content_type: guess_content_type(&filename).to_string(),
            filename,
            bytes,
        };
        let url = client.upload_generic_package(
            ctx.project,
            ctx.package_name,
            ctx.package_version,
            &asset_file,
        )?;
        let link = client.create_asset_link(
            ctx.project,
            &release_res.tag_name,
            &asset_file.filename,
            &url,
        )?;
        release_res.assets.links.push(link);
    }
    Ok(checksum_entries)
}

fn upload_missing_checksums<C: GitLabClient + ?Sized>(
    config: &PublishConfig,
    checksum_entries: &[(String, String)],
    ctx: &UploadContext<'_>,
    client: &C,
    release_res: &mut ReleaseResponse,
) -> Result<(), PluginError> {
    let should_upload = config.checksums.unwrap_or(!checksum_entries.is_empty());
    if !should_upload || checksum_entries.is_empty() || ctx.existing_links.contains("checksums.txt")
    {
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
    let url = client.upload_generic_package(
        ctx.project,
        &config.package_name,
        ctx.package_version,
        &checksum_asset,
    )?;
    let link = client.create_asset_link(
        ctx.project,
        &release_res.tag_name,
        &checksum_asset.filename,
        &url,
    )?;
    release_res.assets.links.push(link);
    Ok(())
}

#[cfg(test)]
mod tests;
