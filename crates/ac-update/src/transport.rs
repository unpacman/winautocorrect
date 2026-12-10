//! The only network code in the project. Strictly HTTPS (plain HTTP only to loopback, which
//! exists so the transport can be tested against a local server), bounded size, short timeouts.

use crate::{UpdateError, UpdateResult};

pub trait Transport: Send + Sync {
    /// GET `url`, failing if the body would exceed `max_bytes`.
    fn get(&self, url: &str, max_bytes: usize) -> UpdateResult<Vec<u8>>;
}

/// `https://` always; `http://` only for `127.0.0.1` / `localhost` when `allow_loopback_http`.
pub fn url_allowed(url: &str, allow_loopback_http: bool) -> bool {
    if url.len() > 2048 || url.contains(['\0', '\n', '\r', ' ']) {
        return false;
    }
    if let Some(rest) = url.strip_prefix("https://") {
        return !rest.is_empty() && !rest.starts_with('/') && !rest.contains('@');
    }
    if allow_loopback_http {
        if let Some(rest) = url.strip_prefix("http://") {
            let host = rest.split(['/', ':']).next().unwrap_or("");
            return host == "127.0.0.1" || host == "localhost";
        }
    }
    false
}

/// Resolves a pack URL (absolute, or relative to the manifest's directory).
pub fn resolve_url(manifest_url: &str, pack_url: &str) -> String {
    if pack_url.starts_with("https://") || pack_url.starts_with("http://") {
        return pack_url.to_string();
    }
    let base = manifest_url
        .rsplit_once('/')
        .map_or(manifest_url, |(b, _)| b);
    format!("{}/{}", base, pack_url.trim_start_matches('/'))
}

#[cfg(feature = "http")]
pub struct UreqTransport {
    pub allow_loopback_http: bool,
}

#[cfg(feature = "http")]
impl UreqTransport {
    pub fn new() -> Self {
        Self {
            allow_loopback_http: false,
        }
    }
}

#[cfg(feature = "http")]
impl Default for UreqTransport {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(feature = "http")]
impl Transport for UreqTransport {
    fn get(&self, url: &str, max_bytes: usize) -> UpdateResult<Vec<u8>> {
        if !url_allowed(url, self.allow_loopback_http) {
            return Err(UpdateError::Network(
                "refusing non-HTTPS or unsafe URL".into(),
            ));
        }
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(std::time::Duration::from_secs(120)))
            .timeout_connect(Some(std::time::Duration::from_secs(15)))
            .max_redirects(3)
            .https_only(!self.allow_loopback_http)
            .build()
            .into();
        let mut resp = agent
            .get(url)
            .header("User-Agent", "WinAutoCorrect-dictionary-updater")
            .call()
            .map_err(|e| UpdateError::Network(e.to_string()))?;
        resp.body_mut()
            .with_config()
            .limit(max_bytes as u64)
            .read_to_vec()
            .map_err(|e| UpdateError::Network(e.to_string()))
    }
}
