//! Webhook HTTP client trait, Extism WASM adapter, and native mock client.

use crate::config::redact_webhook_url;
use crate::error::PluginError;
use crate::format::truncate_chars;
use std::collections::BTreeMap;

/// User-Agent header sent with every outbound webhook request.
pub const USER_AGENT: &str = "cutver-plugin-webhook-notify";

const MAX_ERROR_BODY_CHARS: usize = 300;

/// HTTP client port for posting JSON webhook payloads.
pub trait WebhookClient {
    /// Sends an HTTP POST request with a JSON body and returns the 2xx status code.
    ///
    /// # Errors
    ///
    /// Returns [`PluginError::WebhookHttp`] on non-2xx responses and [`PluginError::Http`] on
    /// transport failures. Both redact sensitive parts of `url`.
    fn post_json(
        &self,
        url: &str,
        headers: &BTreeMap<String, String>,
        body: &str,
    ) -> Result<u16, PluginError>;
}

/// Validates that `status` is in `200..=299`, returning a redacted error otherwise.
pub fn check_http_status(url: &str, status: u16, body: &[u8]) -> Result<u16, PluginError> {
    if (200..=299).contains(&status) {
        return Ok(status);
    }
    let decoded = String::from_utf8_lossy(body);
    let trimmed = decoded.trim();
    let message = if trimmed.is_empty() {
        format!("unexpected HTTP status {status}")
    } else {
        truncate_chars(trimmed, MAX_ERROR_BODY_CHARS)
    };
    Err(PluginError::WebhookHttp {
        status,
        target: redact_webhook_url(url),
        message,
    })
}

/// Extism host HTTP implementation used on `wasm32-wasip1`.
#[cfg(target_arch = "wasm32")]
#[derive(Debug, Default, Clone, Copy)]
pub struct ExtismWebhookClient;

#[cfg(target_arch = "wasm32")]
impl WebhookClient for ExtismWebhookClient {
    fn post_json(
        &self,
        url: &str,
        headers: &BTreeMap<String, String>,
        body: &str,
    ) -> Result<u16, PluginError> {
        let mut req = extism_pdk::HttpRequest::new(url)
            .with_method("POST")
            .with_header("Content-Type", "application/json")
            .with_header("User-Agent", USER_AGENT);

        for (name, value) in headers {
            if !name.trim().is_empty() {
                req = req.with_header(name, value);
            }
        }

        let res = extism_pdk::http::request::<&str>(&req, Some(body)).map_err(|err| {
            PluginError::Http {
                target: redact_webhook_url(url),
                reason: err.to_string(),
            }
        })?;

        check_http_status(url, res.status_code(), &res.body())
    }
}

/// Recorded outbound webhook call captured by [`MockWebhookClient`].
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedRequest {
    /// Target URL passed to `post_json`.
    pub url: String,
    /// Custom headers passed to `post_json`.
    pub headers: BTreeMap<String, String>,
    /// Serialized JSON request body.
    pub body: String,
}

/// In-memory mock implementation of [`WebhookClient`] for native unit tests.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
pub struct MockWebhookClient {
    status: u16,
    response_body: Vec<u8>,
    transport_error: Option<String>,
    requests: std::sync::Mutex<Vec<RecordedRequest>>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Default for MockWebhookClient {
    fn default() -> Self {
        Self::with_status(200)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl MockWebhookClient {
    /// Creates a mock returning `status` with an empty response body.
    pub fn with_status(status: u16) -> Self {
        Self {
            status,
            response_body: Vec::new(),
            transport_error: None,
            requests: std::sync::Mutex::new(Vec::new()),
        }
    }

    /// Creates a mock returning `status` and `body`.
    pub fn with_response(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            response_body: body.into(),
            transport_error: None,
            requests: std::sync::Mutex::new(Vec::new()),
        }
    }

    /// Creates a mock returning a transport error.
    pub fn with_transport_error(reason: impl Into<String>) -> Self {
        Self {
            status: 0,
            response_body: Vec::new(),
            transport_error: Some(reason.into()),
            requests: std::sync::Mutex::new(Vec::new()),
        }
    }

    /// Returns all requests recorded so far.
    pub fn recorded_requests(&self) -> Vec<RecordedRequest> {
        self.requests
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone()
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl WebhookClient for MockWebhookClient {
    fn post_json(
        &self,
        url: &str,
        headers: &BTreeMap<String, String>,
        body: &str,
    ) -> Result<u16, PluginError> {
        self.requests
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .push(RecordedRequest {
                url: url.to_string(),
                headers: headers.clone(),
                body: body.to_string(),
            });

        if let Some(reason) = &self.transport_error {
            return Err(PluginError::Http {
                target: redact_webhook_url(url),
                reason: reason.clone(),
            });
        }

        check_http_status(url, self.status, &self.response_body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_http_204_no_content() {
        let client = MockWebhookClient::with_status(204);
        let status = client
            .post_json(
                "https://discord.com/api/webhooks/123/SECRET",
                &BTreeMap::new(),
                "{}",
            )
            .unwrap();
        assert_eq!(status, 204);
        assert_eq!(client.recorded_requests().len(), 1);
    }

    #[test]
    fn non_2xx_returns_redacted_truncated_error() {
        let long_body = "x".repeat(500);
        let secret_url = "https://hooks.slack.com/services/T111/B222/NEVER_LEAK_ME";
        let client = MockWebhookClient::with_response(500, long_body.into_bytes());
        let err = client
            .post_json(secret_url, &BTreeMap::new(), "{}")
            .unwrap_err();

        let rendered = err.to_string();
        assert!(!rendered.contains("NEVER_LEAK_ME"));
        assert!(rendered.contains("https://hooks.slack.com/<redacted>"));
        match err {
            PluginError::WebhookHttp {
                status,
                target,
                message,
            } => {
                assert_eq!(status, 500);
                assert_eq!(target, "https://hooks.slack.com/<redacted>");
                assert_eq!(message.chars().count(), MAX_ERROR_BODY_CHARS);
                assert!(message.ends_with("..."));
            }
            other => panic!("unexpected error variant: {other:?}"),
        }
    }

    #[test]
    fn transport_error_redacts_url() {
        let secret_url = "https://discord.com/api/webhooks/99/SECRET_VALUE";
        let client = MockWebhookClient::with_transport_error("connection reset");
        let err = client
            .post_json(secret_url, &BTreeMap::new(), "{}")
            .unwrap_err();

        assert!(!err.to_string().contains("SECRET_VALUE"));
        assert!(matches!(
            err,
            PluginError::Http { ref target, ref reason }
                if target == "https://discord.com/<redacted>" && reason == "connection reset"
        ));
    }
}
