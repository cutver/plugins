//! GitLab REST API v4 client trait, Extism WASM HTTP adapter, and host mock.

use crate::error::PluginError;
use crate::types::{
    AssetFile, CreateReleaseRequest, ProjectRef, ReleaseLink, ReleaseResponse, UpdateReleaseRequest,
};

/// Trait defining operations performed against the GitLab REST API v4.
pub trait GitLabClient {
    /// Validates that the configured credential can access the project.
    fn check_project_access(&self, project: &ProjectRef) -> Result<(), PluginError>;

    /// Checks whether a Git tag already exists on the remote repository.
    fn tag_exists(&self, project: &ProjectRef, tag: &str) -> Result<bool, PluginError>;

    /// Finds an existing release for `tag`, if present.
    fn find_release_by_tag(
        &self,
        project: &ProjectRef,
        tag: &str,
    ) -> Result<Option<ReleaseResponse>, PluginError>;

    /// Creates a new release in the project.
    fn create_release(
        &self,
        project: &ProjectRef,
        req: &CreateReleaseRequest,
    ) -> Result<ReleaseResponse, PluginError>;

    /// Updates an existing release in the project.
    fn update_release(
        &self,
        project: &ProjectRef,
        tag: &str,
        req: &UpdateReleaseRequest,
    ) -> Result<ReleaseResponse, PluginError>;

    /// Uploads a file to the GitLab Generic Package Registry and returns its download URL.
    fn upload_generic_package(
        &self,
        project: &ProjectRef,
        package_name: &str,
        package_version: &str,
        asset: &AssetFile,
    ) -> Result<String, PluginError>;

    /// Creates a release asset link pointing to an uploaded package URL.
    fn create_asset_link(
        &self,
        project: &ProjectRef,
        tag: &str,
        name: &str,
        url: &str,
    ) -> Result<ReleaseLink, PluginError>;

    /// Deletes a release asset link by ID (HTTP 200, 204, and 404 are accepted).
    fn delete_asset_link(
        &self,
        project: &ProjectRef,
        tag: &str,
        link_id: u64,
    ) -> Result<(), PluginError>;
}

/// Default implementation of [`GitLabClient`] using Extism HTTP host calls in WebAssembly.
#[cfg(target_arch = "wasm32")]
#[derive(Debug, Clone)]
pub struct ExtismGitLabClient {
    auth: Option<crate::types::GitLabAuth>,
    api_base: String,
}

#[cfg(target_arch = "wasm32")]
impl ExtismGitLabClient {
    /// Creates a new client with optional authentication and a normalized API v4 base URL.
    pub fn new(auth: Option<crate::types::GitLabAuth>, api_base: String) -> Self {
        Self {
            auth,
            api_base: api_base.trim_end_matches('/').to_string(),
        }
    }

    fn build_request(&self, method: &str, url: &str) -> extism_pdk::HttpRequest {
        use crate::http_contract::USER_AGENT;

        let req = extism_pdk::HttpRequest::new(url)
            .with_method(method)
            .with_header("User-Agent", USER_AGENT)
            .with_header("Accept", "application/json");
        match &self.auth {
            Some(auth) => {
                let (header_name, header_value) = auth.header();
                req.with_header(header_name, header_value)
            }
            None => req,
        }
    }

    fn send_empty(&self, method: &str, url: &str) -> Result<extism_pdk::HttpResponse, PluginError> {
        let req = self.build_request(method, url);
        extism_pdk::http::request::<&str>(&req, None).map_err(|err| PluginError::Http {
            url: url.to_string(),
            reason: err.to_string(),
        })
    }

    fn send_json<T: serde::Serialize>(
        &self,
        method: &str,
        url: &str,
        payload: &T,
    ) -> Result<extism_pdk::HttpResponse, PluginError> {
        let body = serde_json::to_string(payload).map_err(PluginError::Response)?;
        let req = self
            .build_request(method, url)
            .with_header("Content-Type", "application/json");
        extism_pdk::http::request::<&str>(&req, Some(&body)).map_err(|err| PluginError::Http {
            url: url.to_string(),
            reason: err.to_string(),
        })
    }
}

#[cfg(target_arch = "wasm32")]
fn api_error(status: u16, endpoint: String, body: &[u8]) -> PluginError {
    PluginError::GitLabApi {
        status,
        endpoint,
        message: String::from_utf8_lossy(body).to_string(),
    }
}

#[cfg(target_arch = "wasm32")]
fn parse_release_response(
    status: u16,
    endpoint: String,
    body: &[u8],
) -> Result<ReleaseResponse, PluginError> {
    serde_json::from_slice(body).map_err(|err| PluginError::GitLabApi {
        status,
        endpoint,
        message: format!("failed to parse release response JSON: {err}"),
    })
}

#[cfg(target_arch = "wasm32")]
impl GitLabClient for ExtismGitLabClient {
    fn check_project_access(&self, project: &ProjectRef) -> Result<(), PluginError> {
        let url = format!("{}/projects/{}", self.api_base, project.encoded());
        let res = self.send_empty("GET", &url)?;
        let status = res.status_code();
        if status != 200 {
            return Err(api_error(status, url, &res.body()));
        }
        Ok(())
    }

    fn tag_exists(&self, project: &ProjectRef, tag: &str) -> Result<bool, PluginError> {
        let encoded_tag = crate::http_contract::encode_tag_path(tag);
        let url = format!(
            "{}/projects/{}/repository/tags/{encoded_tag}",
            self.api_base,
            project.encoded()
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
        project: &ProjectRef,
        tag: &str,
    ) -> Result<Option<ReleaseResponse>, PluginError> {
        let encoded_tag = crate::http_contract::encode_tag_path(tag);
        let url = format!(
            "{}/projects/{}/releases/{encoded_tag}",
            self.api_base,
            project.encoded()
        );
        let res = self.send_empty("GET", &url)?;
        match res.status_code() {
            200 => parse_release_response(200, url, &res.body()).map(Some),
            404 => Ok(None),
            status => Err(api_error(status, url, &res.body())),
        }
    }

    fn create_release(
        &self,
        project: &ProjectRef,
        req: &CreateReleaseRequest,
    ) -> Result<ReleaseResponse, PluginError> {
        let url = format!("{}/projects/{}/releases", self.api_base, project.encoded());
        let res = self.send_json("POST", &url, req)?;
        let status = res.status_code();
        if status != 200 && status != 201 {
            return Err(api_error(status, url, &res.body()));
        }
        parse_release_response(status, url, &res.body())
    }

    fn update_release(
        &self,
        project: &ProjectRef,
        tag: &str,
        req: &UpdateReleaseRequest,
    ) -> Result<ReleaseResponse, PluginError> {
        let encoded_tag = crate::http_contract::encode_tag_path(tag);
        let url = format!(
            "{}/projects/{}/releases/{encoded_tag}",
            self.api_base,
            project.encoded()
        );
        let res = self.send_json("PUT", &url, req)?;
        let status = res.status_code();
        if status != 200 {
            return Err(api_error(status, url, &res.body()));
        }
        parse_release_response(status, url, &res.body())
    }

    fn upload_generic_package(
        &self,
        project: &ProjectRef,
        package_name: &str,
        package_version: &str,
        asset: &AssetFile,
    ) -> Result<String, PluginError> {
        let url = crate::http_contract::generic_package_url(
            &self.api_base,
            project,
            package_name,
            package_version,
            &asset.filename,
        );
        let req = self
            .build_request("PUT", &url)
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
        Ok(url)
    }

    fn create_asset_link(
        &self,
        project: &ProjectRef,
        tag: &str,
        name: &str,
        asset_url: &str,
    ) -> Result<ReleaseLink, PluginError> {
        let encoded_tag = crate::http_contract::encode_tag_path(tag);
        let url = format!(
            "{}/projects/{}/releases/{encoded_tag}/assets/links",
            self.api_base,
            project.encoded()
        );
        let body = crate::types::CreateAssetLinkRequest {
            name,
            url: asset_url,
            link_type: "package",
        };
        let res = self.send_json("POST", &url, &body)?;
        let status = res.status_code();
        if status != 200 && status != 201 {
            return Err(api_error(status, url, &res.body()));
        }
        serde_json::from_slice(&res.body()).map_err(|err| PluginError::GitLabApi {
            status,
            endpoint: url,
            message: format!("failed to parse asset link response JSON: {err}"),
        })
    }

    fn delete_asset_link(
        &self,
        project: &ProjectRef,
        tag: &str,
        link_id: u64,
    ) -> Result<(), PluginError> {
        let encoded_tag = crate::http_contract::encode_tag_path(tag);
        let url = format!(
            "{}/projects/{}/releases/{encoded_tag}/assets/links/{link_id}",
            self.api_base,
            project.encoded()
        );
        let res = self.send_empty("DELETE", &url)?;
        match res.status_code() {
            200 | 204 | 404 => Ok(()),
            status => Err(api_error(status, url, &res.body())),
        }
    }
}

/// Recorded generic package upload stored by [`MockGitLabClient`].
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadedPackageRecord {
    pub project: String,
    pub package_name: String,
    pub package_version: String,
    pub filename: String,
    pub content_type: String,
    pub bytes: Vec<u8>,
    pub url: String,
}

/// In-memory mock implementation of [`GitLabClient`] for unit and integration testing.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
pub struct MockGitLabClient {
    pub allow_access: bool,
    pub api_base: String,
    pub existing_tags: std::collections::HashSet<String>,
    pub existing_releases: std::sync::Mutex<Vec<ReleaseResponse>>,
    pub created_releases: std::sync::Mutex<Vec<(String, CreateReleaseRequest)>>,
    pub updated_releases: std::sync::Mutex<Vec<(String, String, UpdateReleaseRequest)>>,
    pub uploaded_packages: std::sync::Mutex<Vec<UploadedPackageRecord>>,
    pub created_links: std::sync::Mutex<Vec<(String, String, String, String)>>,
    pub deleted_links: std::sync::Mutex<Vec<(String, String, u64)>>,
    pub fail_create_with_409: bool,
    pub next_link_id: std::sync::atomic::AtomicU64,
}

#[cfg(not(target_arch = "wasm32"))]
impl Default for MockGitLabClient {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl MockGitLabClient {
    pub fn new() -> Self {
        Self {
            allow_access: true,
            api_base: crate::http_contract::DEFAULT_API_BASE.to_string(),
            existing_tags: std::collections::HashSet::new(),
            existing_releases: std::sync::Mutex::new(Vec::new()),
            created_releases: std::sync::Mutex::new(Vec::new()),
            updated_releases: std::sync::Mutex::new(Vec::new()),
            uploaded_packages: std::sync::Mutex::new(Vec::new()),
            created_links: std::sync::Mutex::new(Vec::new()),
            deleted_links: std::sync::Mutex::new(Vec::new()),
            fail_create_with_409: false,
            next_link_id: std::sync::atomic::AtomicU64::new(1),
        }
    }

    pub fn with_api_base(mut self, api_base: impl Into<String>) -> Self {
        self.api_base = api_base.into().trim_end_matches('/').to_string();
        self
    }

    pub fn with_tag(mut self, tag: impl Into<String>) -> Self {
        self.existing_tags.insert(tag.into());
        self
    }

    pub fn with_existing_release(self, release: ReleaseResponse) -> Self {
        self.existing_releases
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(release);
        self
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl GitLabClient for MockGitLabClient {
    fn check_project_access(&self, project: &ProjectRef) -> Result<(), PluginError> {
        if self.allow_access {
            return Ok(());
        }
        Err(PluginError::GitLabApi {
            status: 403,
            endpoint: format!("{}/projects/{}", self.api_base, project.encoded()),
            message: "Access forbidden in mock".to_string(),
        })
    }

    fn tag_exists(&self, _project: &ProjectRef, tag: &str) -> Result<bool, PluginError> {
        Ok(self.existing_tags.contains(tag))
    }

    fn find_release_by_tag(
        &self,
        _project: &ProjectRef,
        tag: &str,
    ) -> Result<Option<ReleaseResponse>, PluginError> {
        let releases = self
            .existing_releases
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(releases.iter().find(|item| item.tag_name == tag).cloned())
    }

    fn create_release(
        &self,
        project: &ProjectRef,
        req: &CreateReleaseRequest,
    ) -> Result<ReleaseResponse, PluginError> {
        if self.fail_create_with_409 {
            return Err(PluginError::GitLabApi {
                status: 409,
                endpoint: format!("{}/projects/{}/releases", self.api_base, project.encoded()),
                message: "Release already exists".to_string(),
            });
        }
        self.created_releases
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((project.as_str().to_string(), req.clone()));

        let web_base = self
            .api_base
            .strip_suffix("/api/v4")
            .unwrap_or(&self.api_base);
        let created = ReleaseResponse {
            tag_name: req.tag_name.clone(),
            name: Some(req.name.clone()),
            description: Some(req.description.clone()),
            links: crate::types::ReleaseLinks {
                self_url: Some(format!(
                    "{web_base}/{}/-/releases/{}",
                    project.as_str(),
                    crate::http_contract::encode_tag_path(&req.tag_name)
                )),
            },
            assets: crate::types::ReleaseAssets::default(),
        };
        self.existing_releases
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(created.clone());
        Ok(created)
    }

    fn update_release(
        &self,
        project: &ProjectRef,
        tag: &str,
        req: &UpdateReleaseRequest,
    ) -> Result<ReleaseResponse, PluginError> {
        self.updated_releases
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((project.as_str().to_string(), tag.to_string(), req.clone()));

        let mut releases = self
            .existing_releases
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(existing) = releases.iter_mut().find(|item| item.tag_name == tag) else {
            return Err(PluginError::ReleaseNotFound {
                tag: tag.to_string(),
            });
        };
        if let Some(ref name) = req.name {
            existing.name = Some(name.clone());
        }
        if let Some(ref description) = req.description {
            existing.description = Some(description.clone());
        }
        Ok(existing.clone())
    }

    fn upload_generic_package(
        &self,
        project: &ProjectRef,
        package_name: &str,
        package_version: &str,
        asset: &AssetFile,
    ) -> Result<String, PluginError> {
        let url = crate::http_contract::generic_package_url(
            &self.api_base,
            project,
            package_name,
            package_version,
            &asset.filename,
        );
        self.uploaded_packages
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(UploadedPackageRecord {
                project: project.as_str().to_string(),
                package_name: package_name.to_string(),
                package_version: package_version.to_string(),
                filename: asset.filename.clone(),
                content_type: asset.content_type.clone(),
                bytes: asset.bytes.clone(),
                url: url.clone(),
            });
        Ok(url)
    }

    fn create_asset_link(
        &self,
        project: &ProjectRef,
        tag: &str,
        name: &str,
        url: &str,
    ) -> Result<ReleaseLink, PluginError> {
        let id = self
            .next_link_id
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.created_links
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((
                project.as_str().to_string(),
                tag.to_string(),
                name.to_string(),
                url.to_string(),
            ));

        let link = ReleaseLink {
            id,
            name: name.to_string(),
            url: url.to_string(),
            direct_asset_url: Some(url.to_string()),
        };

        let mut releases = self
            .existing_releases
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(release) = releases.iter_mut().find(|item| item.tag_name == tag) {
            release.assets.links.push(link.clone());
        }
        Ok(link)
    }

    fn delete_asset_link(
        &self,
        project: &ProjectRef,
        tag: &str,
        link_id: u64,
    ) -> Result<(), PluginError> {
        self.deleted_links
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((project.as_str().to_string(), tag.to_string(), link_id));

        let mut releases = self
            .existing_releases
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(release) = releases.iter_mut().find(|item| item.tag_name == tag) {
            release.assets.links.retain(|link| link.id != link_id);
        }
        Ok(())
    }
}
