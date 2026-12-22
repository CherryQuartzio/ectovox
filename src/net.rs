use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use reqwest::Url;
use reqwest::redirect::Policy;

use crate::error::AppError;

pub const MAX_SOURCE_BODY_BYTES: usize = 25 * 1024 * 1024; // 25 MiB
pub const MAX_EMBED_BODY_BYTES: usize = 8 * 1024 * 1024; // 8 MiB

/// Strip the URL (and any query-string secrets like Ghost's `?key=`) from reqwest errors.
pub fn sanitize_reqwest_error(err: reqwest::Error) -> String {
    err.without_url().to_string()
}

/// Returns `true` if `ip` is link-local, metadata, unspecified, or multicast.
fn is_always_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_link_local() // 169.254.0.0/16 (cloud metadata)
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
        }
        IpAddr::V6(v6) => {
            v6.is_unspecified() || v6.is_multicast() || (v6.segments()[0] & 0xffc0) == 0xfe80 // fe80::/10 link-local
        }
    }
}

/// Returns `true` if `ip` is loopback or private RFC1918/ULA.
fn is_private_or_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private(),
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || (v6.segments()[0] & 0xfe00) == 0xfc00 // fc00::/7 ULA
                || v6
                    .to_ipv4_mapped()
                    .is_some_and(|m| m.is_loopback() || m.is_private() || m.is_link_local())
        }
    }
}

/// Validate an outbound URL against SSRF rules.
/// Always blocks non-http(s) schemes and link-local/metadata addresses.
/// Loopback/private hosts require explicit opt-in (`allow_private = true`).
pub fn validate_outbound_url(raw: &str, allow_private: bool) -> Result<Url, AppError> {
    let url = Url::parse(raw.trim())
        .map_err(|e| AppError::BadRequest(format!("Invalid URL '{raw}': {e}")))?;
    match url.scheme() {
        "http" | "https" => {}
        other => {
            return Err(AppError::BadRequest(format!(
                "Unsupported URL scheme '{other}'; only http and https are allowed"
            )));
        }
    }

    let Some(host_str) = url.host_str() else {
        return Err(AppError::BadRequest("URL must include a hostname".into()));
    };
    let clean_host = host_str.trim_start_matches('[').trim_end_matches(']');

    if !allow_private && clean_host.eq_ignore_ascii_case("localhost") {
        return Err(AppError::BadRequest(
            "Loopback URLs are blocked unless 'Allow private/local URLs' is enabled in Access settings"
                .into(),
        ));
    }

    if let Ok(ip) = clean_host.parse::<IpAddr>() {
        if is_always_blocked_ip(ip) {
            return Err(AppError::BadRequest(format!(
                "Outbound requests to {ip} are blocked"
            )));
        }
        if !allow_private && is_private_or_loopback_ip(ip) {
            return Err(AppError::BadRequest(
                "Private/loopback URLs are blocked unless 'Allow private/local URLs' is enabled in Access settings"
                    .into(),
            ));
        }
    }

    Ok(url)
}

/// Build an HTTP client whose redirect policy re-validates every hop against SSRF rules.
pub fn build_safe_http_client(allow_private: bool) -> Result<reqwest::Client, AppError> {
    let policy = Policy::custom(move |attempt| {
        if attempt.previous().len() >= 5 {
            return attempt.error("too many redirects");
        }
        match validate_outbound_url(attempt.url().as_str(), allow_private) {
            Ok(_) => attempt.follow(),
            Err(err) => attempt.error(err.to_string()),
        }
    });

    reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .redirect(policy)
        .user_agent(concat!("ectovox/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| AppError::Internal(format!("failed to build safe http client: {e}")))
}

/// Read an HTTP response body into UTF-8 text while enforcing a hard byte limit.
pub async fn read_bounded_text(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<String, AppError> {
    if let Some(len) = resp.content_length()
        && len as usize > max_bytes
    {
        return Err(AppError::BadRequest(format!(
            "Response exceeds maximum allowed size ({max_bytes} bytes)"
        )));
    }

    let mut buf = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| {
        AppError::BadRequest(format!(
            "Failed reading response body: {}",
            sanitize_reqwest_error(e)
        ))
    })? {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(AppError::BadRequest(format!(
                "Response exceeds maximum allowed size ({max_bytes} bytes)"
            )));
        }
        buf.extend_from_slice(&chunk);
    }

    String::from_utf8(buf)
        .map_err(|e| AppError::BadRequest(format!("Response body is not valid UTF-8: {e}")))
}

/// Return the allowed root directory for local Quartz static sites.
pub fn allowed_quartz_root(data_dir: &Path) -> PathBuf {
    if let Ok(custom) = std::env::var("ECTOVOX_QUARTZ_ROOT")
        && !custom.trim().is_empty()
    {
        return PathBuf::from(custom.trim());
    }
    data_dir.join("quartz")
}

/// Canonicalize a local Quartz directory and ensure it stays inside `root`.
pub fn validate_local_quartz_dir(dir: &Path, root: &Path) -> Result<PathBuf, AppError> {
    std::fs::create_dir_all(root).ok();
    let canon_root = std::fs::canonicalize(root).map_err(|e| {
        AppError::BadRequest(format!(
            "Allowed Quartz root '{}' is not accessible: {e}",
            root.display()
        ))
    })?;
    let canon_dir = std::fs::canonicalize(dir).map_err(|e| {
        AppError::BadRequest(format!(
            "Local Quartz directory '{}' could not be opened: {e}",
            dir.display()
        ))
    })?;
    if !canon_dir.starts_with(&canon_root) {
        return Err(AppError::BadRequest(format!(
            "Local Quartz path must reside inside '{}'",
            canon_root.display()
        )));
    }
    Ok(canon_dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_metadata_and_private_urls_by_default() {
        assert!(validate_outbound_url("https://example.com", false).is_ok());
        assert!(validate_outbound_url("file:///etc/passwd", false).is_err());
        assert!(validate_outbound_url("http://169.254.169.254/latest/meta-data", false).is_err());
        assert!(validate_outbound_url("http://169.254.169.254/latest/meta-data", true).is_err());
        assert!(validate_outbound_url("http://127.0.0.1:11434", false).is_err());
        assert!(validate_outbound_url("http://127.0.0.1:11434", true).is_ok());
        assert!(validate_outbound_url("http://192.168.1.50:11434", false).is_err());
        assert!(validate_outbound_url("http://192.168.1.50:11434", true).is_ok());
    }
}
