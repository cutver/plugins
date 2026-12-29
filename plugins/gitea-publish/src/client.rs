//! Gitea / Forgejo / Codeberg REST API v1 client trait, Extism WASM adapter, and mock client.

use crate::error::PluginError;
use crate::types::{
    AssetFile, CreateReleaseRequest, ReleaseAssetInfo, ReleaseResponse, Repository,
    UpdateReleaseRequest,
};

/// Operations performed against the Gitea / Forgejo / Codeberg REST API v1.
pub trait GiteaClient {
    /// Validates that the token can access the repository (`GET /repos/{owner}/{repo}`).
    fn check_repository_access(&self, repo: &Repository) -> Result<(), PluginError>;

    /// Checks whether a Git tag already exists (`GET /repos/{owner}/{repo}/tags/{tag}`).
    fn tag_exists(&self, repo: &Repository, tag: &str) -> Result<bool, PluginError>;

    /// Finds an existing release (published or draft) for `tag`, if present.
    fn find_release_by_tag(
        &self,
        repo: &Repository,
        tag: &str,
    ) -> Result<Option<ReleaseResponse>, PluginError>;

    /// Creates a new release (`POST /repos/{owner}/{repo}/releases`).
    fn create_release(
        &self,
        repo: &Repository,
        req: &CreateReleaseRequest,
    ) -> Result<ReleaseResponse, PluginError>;

    /// Updates an existing release (`PATCH /repos/{owner}/{repo}/releases/{release_id}`).
    fn update_release(
        &self,
        repo: &Repository,
        release_id: u64,
        req: &UpdateReleaseRequest,
    ) -> Result<ReleaseResponse, PluginError>;

    /// Uploads an asset via multipart form data (`POST .../releases/{release_id}/assets?name=...`).
    fn upload_asset(
        &self,
        repo: &Repository,
        release_id: u64,
        asset: &AssetFile,
    ) -> Result<ReleaseAssetInfo, PluginError>;

    /// Deletes an existing release asset (`DELETE .../releases/{release_id}/assets/{asset_id}`).
    fn delete_asset(
        &self,
        repo: &Repository,
        release_id: u64,
        asset_id: u64,
    ) -> Result<(), PluginError>;
}

/// Extism HTTP host-call implementation of [`GiteaClient`] for `wasm32-wasip1`.
#[cfg(target_arch = "wasm32")]
#[derive(Debug, Clone)]
pub struct ExtismGiteaClient {
    token: String,
    api_base: Option<String>,
}

#[cfg(target_arch = "wasm32")]
impl ExtismGiteaClient {
    /// Creates a new client with the given token and normalized API v1 base URL.
    pub fn new(token: String, api_base: Option<String>) -> Self {
        let normalized = api_base.map(|url| url.trim().trim_end_matches('/').to_string());
        Self {
            token,
            api_base: normalized,
        }
    }

    fn require_api_base(&self) -> Result<&str, PluginError> {
        self.api_base
            .as_deref()
            .filter(|base| !base.is_empty())
            .ok_or(PluginError::MissingApiUrl)
    }

    fn build_request(&self, method: &str, url: &str) -> extism_pdk::HttpRequest {
        use crate::http_contract::{ACCEPT_JSON, USER_AGENT};

        extism_pdk::HttpRequest::new(url)
            .with_method(method)
            .with_header("User-Agent", USER_AGENT)
            .with_header("Accept", ACCEPT_JSON)
            .with_header("Authorization", format!("token {}", self.token))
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
        api_base: &str,
        repo: &Repository,
        tag: &str,
    ) -> Result<Option<ReleaseResponse>, PluginError> {
        let url = format!("{api_base}/repos/{}/releases?limit=50", repo.as_slug());
        let res = self.send_empty("GET", &url)?;
        let status = res.status_code();
        if status != 200 {
            return Err(api_error(status, url, &res.body()));
        }
        crate::http_contract::find_matching_release_in_list(&res.body(), tag).map_err(|message| {
            PluginError::GiteaApi {
                status,
                endpoint: url,
                message,
            }
        })
    }
}

#[cfg(target_arch = "wasm32")]
fn api_error(status: u16, endpoint: String, body: &[u8]) -> PluginError {
    PluginError::GiteaApi {
        status,
        endpoint,
        message: String::from_utf8_lossy(body).to_string(),
    }
}

#[cfg(target_arch = "wasm32")]
impl GiteaClient for ExtismGiteaClient {
    fn check_repository_access(&self, repo: &Repository) -> Result<(), PluginError> {
        let api_base = self.require_api_base()?;
        let url = format!("{api_base}/repos/{}", repo.as_slug());
        let res = self.send_empty("GET", &url)?;
        let status = res.status_code();
        if status != 200 {
            return Err(api_error(status, url, &res.body()));
        }
        Ok(())
    }

    fn tag_exists(&self, repo: &Repository, tag: &str) -> Result<bool, PluginError> {
        let api_base = self.require_api_base()?;
        let encoded_tag = crate::http_contract::encode_tag_path(tag);
        let url = format!("{api_base}/repos/{}/tags/{encoded_tag}", repo.as_slug());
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
        let api_base = self.require_api_base()?;
        let encoded_tag = crate::http_contract::encode_tag_path(tag);
        let url = format!(
            "{api_base}/repos/{}/releases/tags/{encoded_tag}",
            repo.as_slug()
        );
        let res = self.send_empty("GET", &url)?;
        match res.status_code() {
            200 => serde_json::from_slice(&res.body())
                .map(Some)
                .map_err(|err| PluginError::GiteaApi {
                    status: 200,
                    endpoint: url,
                    message: format!("failed to parse release response JSON: {err}"),
                }),
            404 => self.find_draft_release(api_base, repo, tag),
            status => Err(api_error(status, url, &res.body())),
        }
    }

    fn create_release(
        &self,
        repo: &Repository,
        release_req: &CreateReleaseRequest,
    ) -> Result<ReleaseResponse, PluginError> {
        let api_base = self.require_api_base()?;
        let url = format!("{api_base}/repos/{}/releases", repo.as_slug());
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
        serde_json::from_slice(&res.body()).map_err(|err| PluginError::GiteaApi {
            status,
            endpoint: url,
            message: format!("failed to parse release response JSON: {err}"),
        })
    }

    fn update_release(
        &self,
        repo: &Repository,
        release_id: u64,
        update_req: &UpdateReleaseRequest,
    ) -> Result<ReleaseResponse, PluginError> {
        let api_base = self.require_api_base()?;
        let url = format!("{api_base}/repos/{}/releases/{release_id}", repo.as_slug());
        let body_json = serde_json::to_string(update_req).map_err(PluginError::Response)?;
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
        serde_json::from_slice(&res.body()).map_err(|err| PluginError::GiteaApi {
            status,
            endpoint: url,
            message: format!("failed to parse release response JSON: {err}"),
        })
    }

    fn upload_asset(
        &self,
        repo: &Repository,
        release_id: u64,
        asset: &AssetFile,
    ) -> Result<ReleaseAssetInfo, PluginError> {
        let api_base = self.require_api_base()?;
        let encoded_name = crate::http_contract::percent_encode_query_value(&asset.filename);
        let url = format!(
            "{api_base}/repos/{}/releases/{release_id}/assets?name={encoded_name}",
            repo.as_slug()
        );
        let (boundary, body) = crate::http_contract::build_multipart_attachment(
            &asset.filename,
            &asset.content_type,
            &asset.bytes,
        );
        let content_type_header = format!("multipart/form-data; boundary={boundary}");
        let req = self
            .build_request("POST", &url)
            .with_header("Content-Type", content_type_header);

        let res = extism_pdk::http::request::<&[u8]>(&req, Some(&body)).map_err(|err| {
            PluginError::Http {
                url: url.clone(),
                reason: err.to_string(),
            }
        })?;
        let status = res.status_code();
        if status != 200 && status != 201 {
            return Err(api_error(status, url, &res.body()));
        }
        serde_json::from_slice(&res.body()).map_err(|err| PluginError::GiteaApi {
            status,
            endpoint: url,
            message: format!("failed to parse release asset response JSON: {err}"),
        })
    }

    fn delete_asset(
        &self,
        repo: &Repository,
        release_id: u64,
        asset_id: u64,
    ) -> Result<(), PluginError> {
        let api_base = self.require_api_base()?;
        let url = format!(
            "{api_base}/repos/{}/releases/{release_id}/assets/{asset_id}",
            repo.as_slug()
        );
        let res = self.send_empty("DELETE", &url)?;
        match res.status_code() {
            200 | 204 | 404 => Ok(()),
            status => Err(api_error(status, url, &res.body())),
        }
    }
}

/// In-memory mock implementation of [`GiteaClient`] for host unit and integration tests.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Default)]
pub struct MockGiteaClient {
    pub allow_access: bool,
    pub existing_tags: std::collections::HashSet<String>,
    pub existing_releases: std::sync::Mutex<Vec<ReleaseResponse>>,
    pub created_releases: std::sync::Mutex<Vec<(String, CreateReleaseRequest)>>,
    pub updated_releases: std::sync::Mutex<Vec<(String, u64, UpdateReleaseRequest)>>,
    pub uploaded_assets: std::sync::Mutex<Vec<(u64, String, Vec<u8>)>>,
    pub deleted_assets: std::sync::Mutex<Vec<(u64, u64)>>,
    pub fail_create_with_status: Option<u16>,
    pub next_release_id: std::sync::atomic::AtomicU64,
    pub next_asset_id: std::sync::atomic::AtomicU64,
}

#[cfg(not(target_arch = "wasm32"))]
impl MockGiteaClient {
    pub fn new() -> Self {
        Self {
            allow_access: true,
            existing_tags: std::collections::HashSet::new(),
            existing_releases: std::sync::Mutex::new(Vec::new()),
            created_releases: std::sync::Mutex::new(Vec::new()),
            updated_releases: std::sync::Mutex::new(Vec::new()),
            uploaded_assets: std::sync::Mutex::new(Vec::new()),
            deleted_assets: std::sync::Mutex::new(Vec::new()),
            fail_create_with_status: None,
            next_release_id: std::sync::atomic::AtomicU64::new(1),
            next_asset_id: std::sync::atomic::AtomicU64::new(100),
        }
    }

    pub fn with_tag(mut self, tag: impl Into<String>) -> Self {
        self.existing_tags.insert(tag.into());
        self
    }

    pub fn with_existing_release(self, release: ReleaseResponse) -> Self {
        if let Ok(mut releases) = self.existing_releases.lock() {
            releases.push(release);
        }
        self
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl GiteaClient for MockGiteaClient {
    fn check_repository_access(&self, repo: &Repository) -> Result<(), PluginError> {
        if self.allow_access {
            return Ok(());
        }
        Err(PluginError::GiteaApi {
            status: 403,
            endpoint: format!("https://codeberg.org/api/v1/repos/{}", repo.as_slug()),
            message: "access forbidden in mock".to_string(),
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
        let releases = self
            .existing_releases
            .lock()
            .map_err(|_| PluginError::Http {
                url: "mock".to_string(),
                reason: "mock mutex poisoned".to_string(),
            })?;
        Ok(releases.iter().find(|item| item.tag_name == tag).cloned())
    }

    fn create_release(
        &self,
        repo: &Repository,
        req: &CreateReleaseRequest,
    ) -> Result<ReleaseResponse, PluginError> {
        if let Some(status) = self.fail_create_with_status {
            return Err(PluginError::GiteaApi {
                status,
                endpoint: format!(
                    "https://codeberg.org/api/v1/repos/{}/releases",
                    repo.as_slug()
                ),
                message: "already_exists".to_string(),
            });
        }

        let id = self
            .next_release_id
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.created_releases
            .lock()
            .map_err(|_| PluginError::Http {
                url: "mock".to_string(),
                reason: "mock mutex poisoned".to_string(),
            })?
            .push((repo.as_slug(), req.clone()));

        let created = ReleaseResponse {
            id,
            tag_name: req.tag_name.clone(),
            name: req.name.clone(),
            body: req.body.clone(),
            draft: req.draft,
            prerelease: req.prerelease,
            html_url: format!(
                "https://codeberg.org/{}/releases/tag/{}",
                repo.as_slug(),
                req.tag_name
            ),
            upload_url: format!(
                "https://codeberg.org/api/v1/repos/{}/releases/{id}/assets",
                repo.as_slug()
            ),
            assets: Vec::new(),
        };
        self.existing_releases
            .lock()
            .map_err(|_| PluginError::Http {
                url: "mock".to_string(),
                reason: "mock mutex poisoned".to_string(),
            })?
            .push(created.clone());
        Ok(created)
    }

    fn update_release(
        &self,
        repo: &Repository,
        release_id: u64,
        req: &UpdateReleaseRequest,
    ) -> Result<ReleaseResponse, PluginError> {
        self.updated_releases
            .lock()
            .map_err(|_| PluginError::Http {
                url: "mock".to_string(),
                reason: "mock mutex poisoned".to_string(),
            })?
            .push((repo.as_slug(), release_id, req.clone()));

        let mut releases = self
            .existing_releases
            .lock()
            .map_err(|_| PluginError::Http {
                url: "mock".to_string(),
                reason: "mock mutex poisoned".to_string(),
            })?;
        let Some(release) = releases.iter_mut().find(|item| item.id == release_id) else {
            return Err(PluginError::GiteaApi {
                status: 404,
                endpoint: format!(
                    "https://codeberg.org/api/v1/repos/{}/releases/{release_id}",
                    repo.as_slug()
                ),
                message: "release not found".to_string(),
            });
        };

        if let Some(tag_name) = &req.tag_name {
            release.tag_name = tag_name.clone();
        }
        if let Some(name) = &req.name {
            release.name = name.clone();
        }
        if let Some(body) = &req.body {
            release.body = body.clone();
        }
        if let Some(draft) = req.draft {
            release.draft = draft;
        }
        if let Some(prerelease) = req.prerelease {
            release.prerelease = prerelease;
        }
        Ok(release.clone())
    }

    fn upload_asset(
        &self,
        repo: &Repository,
        release_id: u64,
        asset: &AssetFile,
    ) -> Result<ReleaseAssetInfo, PluginError> {
        let asset_id = self
            .next_asset_id
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.uploaded_assets
            .lock()
            .map_err(|_| PluginError::Http {
                url: "mock".to_string(),
                reason: "mock mutex poisoned".to_string(),
            })?
            .push((release_id, asset.filename.clone(), asset.bytes.clone()));

        let info = ReleaseAssetInfo {
            id: asset_id,
            name: asset.filename.clone(),
            browser_download_url: format!(
                "https://codeberg.org/{}/releases/download/tag/{}",
                repo.as_slug(),
                asset.filename
            ),
        };
        let mut releases = self
            .existing_releases
            .lock()
            .map_err(|_| PluginError::Http {
                url: "mock".to_string(),
                reason: "mock mutex poisoned".to_string(),
            })?;
        if let Some(release) = releases.iter_mut().find(|item| item.id == release_id) {
            release.assets.push(info.clone());
        }
        Ok(info)
    }

    fn delete_asset(
        &self,
        _repo: &Repository,
        release_id: u64,
        asset_id: u64,
    ) -> Result<(), PluginError> {
        self.deleted_assets
            .lock()
            .map_err(|_| PluginError::Http {
                url: "mock".to_string(),
                reason: "mock mutex poisoned".to_string(),
            })?
            .push((release_id, asset_id));
        let mut releases = self
            .existing_releases
            .lock()
            .map_err(|_| PluginError::Http {
                url: "mock".to_string(),
                reason: "mock mutex poisoned".to_string(),
            })?;
        if let Some(release) = releases.iter_mut().find(|item| item.id == release_id) {
            release.assets.retain(|asset| asset.id != asset_id);
        }
        Ok(())
    }
}
