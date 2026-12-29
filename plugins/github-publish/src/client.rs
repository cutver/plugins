//! GitHub API client trait and Extism WASM HTTP adapter.

use crate::error::PluginError;
use crate::types::{
    AssetFile, CreateReleaseRequest, ReleaseResponse, Repository, UpdateReleaseRequest,
    UploadedAssetResponse,
};

pub use crate::http_contract::clean_upload_url;

/// Trait defining the operations performed against the GitHub REST API.
pub trait GitHubClient {
    /// Validates that the token can access the repository with write permissions.
    fn check_repository_access(&self, repo: &Repository) -> Result<(), PluginError>;

    /// Checks if a Git tag already exists on the remote repository.
    fn tag_exists(&self, repo: &Repository, tag: &str) -> Result<bool, PluginError>;

    /// Finds an existing release (published or draft) for `tag`, if present.
    fn find_release_by_tag(
        &self,
        repo: &Repository,
        tag: &str,
    ) -> Result<Option<ReleaseResponse>, PluginError>;

    /// Creates a new release in the repository.
    fn create_release(
        &self,
        repo: &Repository,
        req: &CreateReleaseRequest,
    ) -> Result<ReleaseResponse, PluginError>;

    /// Updates an existing release in the repository.
    fn update_release(
        &self,
        repo: &Repository,
        release_id: u64,
        req: &UpdateReleaseRequest,
    ) -> Result<ReleaseResponse, PluginError>;

    /// Deletes a release asset by ID (treats HTTP 404 as already removed).
    fn delete_asset(&self, repo: &Repository, asset_id: u64) -> Result<(), PluginError>;

    /// Uploads an asset file to a release's upload URL and returns its metadata.
    fn upload_asset_returning(
        &self,
        upload_url_template: &str,
        asset: &AssetFile,
    ) -> Result<UploadedAssetResponse, PluginError>;

    /// Uploads an asset file to a release's asset upload URL.
    fn upload_asset(&self, upload_url_template: &str, asset: &AssetFile)
    -> Result<(), PluginError>;
}

/// Default implementation of [`GitHubClient`] using Extism HTTP host calls in WebAssembly.
#[cfg(target_arch = "wasm32")]
#[derive(Debug, Clone)]
pub struct ExtismGitHubClient {
    token: String,
    api_base: String,
}

#[cfg(target_arch = "wasm32")]
impl ExtismGitHubClient {
    /// Creates a new client with the given Bearer token and optional custom API base URL.
    pub fn new(token: String, custom_api_base: Option<String>) -> Self {
        let api_base = custom_api_base
            .unwrap_or_else(|| "https://api.github.com".to_string())
            .trim_end_matches('/')
            .to_string();
        Self { token, api_base }
    }

    fn build_request(&self, method: &str, url: &str) -> extism_pdk::HttpRequest {
        use crate::http_contract::{ACCEPT_GITHUB_JSON, GITHUB_API_VERSION, USER_AGENT};

        extism_pdk::HttpRequest::new(url)
            .with_method(method)
            .with_header("User-Agent", USER_AGENT)
            .with_header("Accept", ACCEPT_GITHUB_JSON)
            .with_header("X-GitHub-Api-Version", GITHUB_API_VERSION)
            .with_header("Authorization", format!("Bearer {}", self.token))
    }

    fn send_empty(&self, method: &str, url: &str) -> Result<extism_pdk::HttpResponse, PluginError> {
        let req = self.build_request(method, url);
        extism_pdk::http::request::<&str>(&req, None).map_err(|err| PluginError::Http {
            url: url.to_string(),
            reason: err.to_string(),
        })
    }

    fn find_draft_release(
        &self,
        repo: &Repository,
        tag: &str,
    ) -> Result<Option<ReleaseResponse>, PluginError> {
        let url = format!(
            "{}/repos/{}/releases?per_page=100",
            self.api_base,
            repo.as_slug()
        );
        let res = self.send_empty("GET", &url)?;
        let status = res.status_code();
        if status != 200 {
            return Err(api_error(status, url, &res.body()));
        }
        crate::http_contract::find_matching_release_in_list(&res.body(), tag).map_err(|message| {
            PluginError::GitHubApi {
                status,
                endpoint: url,
                message,
            }
        })
    }
}

#[cfg(target_arch = "wasm32")]
fn api_error(status: u16, endpoint: String, body: &[u8]) -> PluginError {
    PluginError::GitHubApi {
        status,
        endpoint,
        message: String::from_utf8_lossy(body).to_string(),
    }
}

#[cfg(target_arch = "wasm32")]
impl GitHubClient for ExtismGitHubClient {
    fn check_repository_access(&self, repo: &Repository) -> Result<(), PluginError> {
        let url = format!("{}/repos/{}", self.api_base, repo.as_slug());
        let res = self.send_empty("GET", &url)?;
        let status = res.status_code();
        if status != 200 {
            return Err(api_error(status, url, &res.body()));
        }
        // GitHub App installation tokens with `contents: write` can report
        // `permissions.push: false` on `GET /repos/{owner}/{repo}`, so HTTP 200
        // validates token and repository reachability without false rejections.
        Ok(())
    }

    fn tag_exists(&self, repo: &Repository, tag: &str) -> Result<bool, PluginError> {
        let encoded_tag = crate::http_contract::encode_tag_path(tag);
        let url = format!(
            "{}/repos/{}/git/ref/tags/{encoded_tag}",
            self.api_base,
            repo.as_slug()
        );
        let res = self.send_empty("GET", &url)?;
        match res.status_code() {
            200 => Ok(true),
            404 => Ok(false),
            status => Err(api_error(status, url, &res.body())),
        }
    }

    fn find_release_by_tag(
        &self,
        repo: &Repository,
        tag: &str,
    ) -> Result<Option<ReleaseResponse>, PluginError> {
        let encoded_tag = crate::http_contract::encode_tag_path(tag);
        let url = format!(
            "{}/repos/{}/releases/tags/{encoded_tag}",
            self.api_base,
            repo.as_slug()
        );
        let res = self.send_empty("GET", &url)?;
        match res.status_code() {
            200 => serde_json::from_slice(&res.body())
                .map(Some)
                .map_err(|err| PluginError::GitHubApi {
                    status: 200,
                    endpoint: url,
                    message: format!("Failed to parse release response JSON: {err}"),
                }),
            404 => self.find_draft_release(repo, tag),
            status => Err(api_error(status, url, &res.body())),
        }
    }

    fn create_release(
        &self,
        repo: &Repository,
        release_req: &CreateReleaseRequest,
    ) -> Result<ReleaseResponse, PluginError> {
        let url = format!("{}/repos/{}/releases", self.api_base, repo.as_slug());
        let body_json = serde_json::to_string(release_req).map_err(PluginError::Response)?;
        let req = self
            .build_request("POST", &url)
            .with_header("Content-Type", "application/json");

        let res = extism_pdk::http::request::<&str>(&req, Some(&body_json)).map_err(|err| {
            PluginError::Http {
                url: url.clone(),
                reason: err.to_string(),
            }
        })?;
        let status = res.status_code();
        if status != 200 && status != 201 {
            return Err(api_error(status, url, &res.body()));
        }
        serde_json::from_slice(&res.body()).map_err(|err| PluginError::GitHubApi {
            status,
            endpoint: url,
            message: format!("Failed to parse release response JSON: {err}"),
        })
    }

    fn update_release(
        &self,
        repo: &Repository,
        release_id: u64,
        release_req: &UpdateReleaseRequest,
    ) -> Result<ReleaseResponse, PluginError> {
        let url = format!(
            "{}/repos/{}/releases/{release_id}",
            self.api_base,
            repo.as_slug()
        );
        let body_json = serde_json::to_string(release_req).map_err(PluginError::Response)?;
        let req = self
            .build_request("PATCH", &url)
            .with_header("Content-Type", "application/json");

        let res = extism_pdk::http::request::<&str>(&req, Some(&body_json)).map_err(|err| {
            PluginError::Http {
                url: url.clone(),
                reason: err.to_string(),
            }
        })?;
        let status = res.status_code();
        if status != 200 {
            return Err(api_error(status, url, &res.body()));
        }
        serde_json::from_slice(&res.body()).map_err(|err| PluginError::GitHubApi {
            status,
            endpoint: url,
            message: format!("Failed to parse release response JSON: {err}"),
        })
    }

    fn delete_asset(&self, repo: &Repository, asset_id: u64) -> Result<(), PluginError> {
        let url = format!(
            "{}/repos/{}/releases/assets/{asset_id}",
            self.api_base,
            repo.as_slug()
        );
        let res = self.send_empty("DELETE", &url)?;
        match res.status_code() {
            200 | 204 | 404 => Ok(()),
            status => Err(api_error(status, url, &res.body())),
        }
    }

    fn upload_asset_returning(
        &self,
        upload_url_template: &str,
        asset: &AssetFile,
    ) -> Result<UploadedAssetResponse, PluginError> {
        let base_url = clean_upload_url(upload_url_template);
        let encoded_name = crate::http_contract::percent_encode_query_value(&asset.filename);
        let url = format!("{base_url}?name={encoded_name}");
        let req = self
            .build_request("POST", &url)
            .with_header("Content-Type", &asset.content_type);

        let res = extism_pdk::http::request::<&[u8]>(&req, Some(&asset.bytes)).map_err(|err| {
            PluginError::Http {
                url: url.clone(),
                reason: err.to_string(),
            }
        })?;
        let status = res.status_code();
        if status != 200 && status != 201 {
            return Err(api_error(status, url, &res.body()));
        }
        serde_json::from_slice(&res.body()).map_err(|err| PluginError::GitHubApi {
            status,
            endpoint: url,
            message: format!("Failed to parse uploaded asset response JSON: {err}"),
        })
    }

    fn upload_asset(
        &self,
        upload_url_template: &str,
        asset: &AssetFile,
    ) -> Result<(), PluginError> {
        self.upload_asset_returning(upload_url_template, asset)
            .map(|_| ())
    }
}

/// In-memory mock implementation of [`GitHubClient`] for unit and integration testing.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Default)]
pub struct MockGitHubClient {
    pub allow_access: bool,
    pub existing_tags: std::collections::HashSet<String>,
    pub existing_releases: std::sync::Mutex<Vec<ReleaseResponse>>,
    pub created_releases: std::sync::Mutex<Vec<(String, CreateReleaseRequest)>>,
    pub updated_releases: std::sync::Mutex<Vec<(String, u64, UpdateReleaseRequest)>>,
    pub deleted_assets: std::sync::Mutex<Vec<(String, u64)>>,
    pub uploaded_assets: std::sync::Mutex<Vec<(String, String, Vec<u8>)>>,
    pub fail_create_with_422: bool,
    pub next_release_id: std::sync::atomic::AtomicU64,
}

#[cfg(not(target_arch = "wasm32"))]
impl MockGitHubClient {
    pub fn new() -> Self {
        Self {
            allow_access: true,
            existing_tags: std::collections::HashSet::new(),
            existing_releases: std::sync::Mutex::new(Vec::new()),
            created_releases: std::sync::Mutex::new(Vec::new()),
            updated_releases: std::sync::Mutex::new(Vec::new()),
            deleted_assets: std::sync::Mutex::new(Vec::new()),
            uploaded_assets: std::sync::Mutex::new(Vec::new()),
            fail_create_with_422: false,
            next_release_id: std::sync::atomic::AtomicU64::new(1),
        }
    }

    pub fn with_tag(mut self, tag: impl Into<String>) -> Self {
        self.existing_tags.insert(tag.into());
        self
    }

    pub fn with_existing_release(self, release: ReleaseResponse) -> Self {
        self.existing_releases.lock().unwrap().push(release);
        self
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl GitHubClient for MockGitHubClient {
    fn check_repository_access(&self, repo: &Repository) -> Result<(), PluginError> {
        if self.allow_access {
            return Ok(());
        }
        Err(PluginError::GitHubApi {
            status: 403,
            endpoint: format!("https://api.github.com/repos/{}", repo.as_slug()),
            message: "Access forbidden in mock".to_string(),
        })
    }

    fn tag_exists(&self, _repo: &Repository, tag: &str) -> Result<bool, PluginError> {
        Ok(self.existing_tags.contains(tag))
    }

    fn find_release_by_tag(
        &self,
        _repo: &Repository,
        tag: &str,
    ) -> Result<Option<ReleaseResponse>, PluginError> {
        let releases = self.existing_releases.lock().unwrap();
        Ok(releases.iter().find(|item| item.tag_name == tag).cloned())
    }

    fn create_release(
        &self,
        repo: &Repository,
        req: &CreateReleaseRequest,
    ) -> Result<ReleaseResponse, PluginError> {
        if self.fail_create_with_422 {
            return Err(PluginError::GitHubApi {
                status: 422,
                endpoint: format!("https://api.github.com/repos/{}/releases", repo.as_slug()),
                message: "already_exists".to_string(),
            });
        }
        let id = self
            .next_release_id
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.created_releases
            .lock()
            .unwrap()
            .push((repo.as_slug(), req.clone()));

        let created = ReleaseResponse {
            id,
            tag_name: req.tag_name.clone(),
            name: Some(req.name.clone()),
            body: Some(req.body.clone()),
            draft: req.draft,
            prerelease: req.prerelease,
            html_url: format!(
                "https://github.com/{}/releases/tag/{}",
                repo.as_slug(),
                req.tag_name
            ),
            upload_url: format!(
                "https://uploads.github.com/repos/{}/releases/{}/assets{{?name,label}}",
                repo.as_slug(),
                id
            ),
            assets: Vec::new(),
        };
        self.existing_releases.lock().unwrap().push(created.clone());
        Ok(created)
    }

    fn update_release(
        &self,
        repo: &Repository,
        release_id: u64,
        req: &UpdateReleaseRequest,
    ) -> Result<ReleaseResponse, PluginError> {
        let updated = {
            let mut releases = self.existing_releases.lock().unwrap();
            let Some(release) = releases.iter_mut().find(|item| item.id == release_id) else {
                return Err(PluginError::GitHubApi {
                    status: 404,
                    endpoint: format!(
                        "https://api.github.com/repos/{}/releases/{release_id}",
                        repo.as_slug()
                    ),
                    message: "Not Found".to_string(),
                });
            };
            if let Some(tag_name) = &req.tag_name {
                release.tag_name = tag_name.clone();
            }
            if let Some(name) = &req.name {
                release.name = Some(name.clone());
            }
            if let Some(body) = &req.body {
                release.body = Some(body.clone());
            }
            if let Some(draft) = req.draft {
                release.draft = draft;
            }
            if let Some(prerelease) = req.prerelease {
                release.prerelease = prerelease;
            }
            release.clone()
        };
        self.updated_releases
            .lock()
            .unwrap()
            .push((repo.as_slug(), release_id, req.clone()));
        Ok(updated)
    }

    fn delete_asset(&self, repo: &Repository, asset_id: u64) -> Result<(), PluginError> {
        self.deleted_assets
            .lock()
            .unwrap()
            .push((repo.as_slug(), asset_id));
        let mut releases = self.existing_releases.lock().unwrap();
        for release in releases.iter_mut() {
            release.assets.retain(|asset| asset.id != asset_id);
        }
        Ok(())
    }

    fn upload_asset_returning(
        &self,
        upload_url_template: &str,
        asset: &AssetFile,
    ) -> Result<UploadedAssetResponse, PluginError> {
        self.uploaded_assets.lock().unwrap().push((
            upload_url_template.to_string(),
            asset.filename.clone(),
            asset.bytes.clone(),
        ));
        let mut releases = self.existing_releases.lock().unwrap();
        if let Some(release) = releases
            .iter_mut()
            .find(|item| item.upload_url == upload_url_template)
        {
            let id = release.assets.iter().map(|item| item.id).max().unwrap_or(0) + 1;
            let browser_download_url = Some(format!(
                "{}/{}",
                release
                    .html_url
                    .replace("/releases/tag/", "/releases/download/"),
                asset.filename
            ));
            release.assets.push(crate::types::ReleaseAssetInfo {
                id,
                name: asset.filename.clone(),
                browser_download_url: browser_download_url.clone(),
            });
            return Ok(UploadedAssetResponse {
                id,
                name: asset.filename.clone(),
                browser_download_url,
            });
        }
        Ok(UploadedAssetResponse {
            id: 1,
            name: asset.filename.clone(),
            browser_download_url: None,
        })
    }

    fn upload_asset(
        &self,
        upload_url_template: &str,
        asset: &AssetFile,
    ) -> Result<(), PluginError> {
        self.upload_asset_returning(upload_url_template, asset)
            .map(|_| ())
    }
}

#[cfg(test)]
mod tests;
