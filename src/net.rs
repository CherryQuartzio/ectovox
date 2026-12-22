use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use reqwest::Url;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::redirect::Policy;

use crate::error::AppError;

pub const MAX_SOURCE_BODY_BYTES: usize = 25 * 1024 * 1024; // 25 MiB
pub const MAX_EMBED_BODY_BYTES: usize = 8 * 1024 * 1024; // 8 MiB

/// Strip the URL (and any query-string secrets like Ghost's `?key=`) from reqwest errors.
pub fn sanitize_reqwest_error(err: reqwest::Error) -> String {
    err.without_url().to_string()
}

/// Normalize IPv4-mapped IPv6 addresses (`::ffff:a.b.c.d`) to plain IPv4 before checking policies.
fn normalize_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6
            .to_ipv4_mapped()
            .map(IpAddr::V4)
            .unwrap_or(IpAddr::V6(v6)),
        v4 => v4,
    }
}

/// Returns `true` if `ip` is link-local, metadata, unspecified, multicast, or broadcast.
fn is_always_blocked_ip(ip: IpAddr) -> bool {
    match normalize_ip(ip) {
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

/// Returns `true` if `ip` is loopback, private RFC1918/ULA, or CGNAT (`100.64.0.0/10`).
fn is_private_or_loopback_ip(ip: IpAddr) -> bool {
    match normalize_ip(ip) {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            let is_cgnat = o[0] == 100 && (64..=127).contains(&o[1]);
            v4.is_loopback() || v4.is_private() || is_cgnat
        }
        IpAddr::V6(v6) => {
            v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00 // fc00::/7 ULA
        }
    }
}

fn check_ip_allowed(ip: IpAddr, allow_private: bool) -> Result<(), String> {
    let norm = normalize_ip(ip);
    if is_always_blocked_ip(norm) {
        return Err(format!("Outbound requests to {norm} are blocked"));
    }
    if !allow_private && is_private_or_loopback_ip(norm) {
        return Err(
            "Private/loopback URLs are blocked unless 'Allow private/local URLs' is enabled in Access settings"
                .into(),
        );
    }
    Ok(())
}

/// Validate an outbound URL syntactically and against literal-IP/localhost SSRF rules.
/// Connect-time DNS resolution is additionally guarded by `SafeDnsResolver`.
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
    let clean_host = host_str
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.');

    if !allow_private && clean_host.eq_ignore_ascii_case("localhost") {
        return Err(AppError::BadRequest(
            "Loopback URLs are blocked unless 'Allow private/local URLs' is enabled in Access settings"
                .into(),
        ));
    }

    if let Ok(ip) = clean_host.parse::<IpAddr>() {
        check_ip_allowed(ip, allow_private).map_err(AppError::BadRequest)?;
    }

    Ok(url)
}

/// DNS resolver that enforces SSRF IP rules on **every** resolved address at connect time,
/// preventing DNS rebinding and hostname-based redirect bypasses.
#[derive(Clone, Copy)]
struct SafeDnsResolver {
    allow_private: bool,
}

impl Resolve for SafeDnsResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let allow_private = self.allow_private;
        let host = name.as_str().to_string();
        Box::pin(async move {
            let addrs = tokio::net::lookup_host((host.as_str(), 0)).await?;
            let mut filtered: Vec<SocketAddr> = Vec::new();
            for addr in addrs {
                check_ip_allowed(addr.ip(), allow_private).map_err(|msg| {
                    std::io::Error::new(std::io::ErrorKind::PermissionDenied, msg)
                })?;
                filtered.push(addr);
            }
            if filtered.is_empty() {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "host resolved to no addresses",
                ))
                    as Box<dyn std::error::Error + Send + Sync>);
            }
            let iter: Addrs = Box::new(filtered.into_iter());
            Ok(iter)
        })
    }
}

fn origin_tuple(url: &Url) -> (String, String, Option<u16>) {
    (
        url.scheme().to_ascii_lowercase(),
        url.host_str().unwrap_or("").to_ascii_lowercase(),
        url.port_or_known_default(),
    )
}

/// Build an SSRF-guarded HTTP client with `Referer` disabled, connect-time DNS filtering,
/// and optional same-origin redirect enforcement (used for Ghost so `?key=` never leaves origin).
pub fn build_safe_http_client(
    allow_private: bool,
    same_origin_only: bool,
    timeout: Duration,
) -> Result<reqwest::Client, AppError> {
    let policy = Policy::custom(move |attempt| {
        if attempt.previous().len() >= 5 {
            return attempt.error("too many redirects");
        }
        if same_origin_only
            && let Some(first) = attempt.previous().first()
            && origin_tuple(first) != origin_tuple(attempt.url())
        {
            return attempt.error("refusing cross-origin redirect for credentialed request");
        }
        match validate_outbound_url(attempt.url().as_str(), allow_private) {
            Ok(_) => attempt.follow(),
            Err(err) => attempt.error(err.to_string()),
        }
    });

    reqwest::Client::builder()
        .timeout(timeout)
        .referer(false)
        .dns_resolver(std::sync::Arc::new(SafeDnsResolver { allow_private }))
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
    fn blocks_metadata_mapped_ipv6_cgnat_and_private_urls() {
        assert!(validate_outbound_url("https://example.com", false).is_ok());
        assert!(validate_outbound_url("file:///etc/passwd", false).is_err());
        assert!(validate_outbound_url("http://localhost./api", false).is_err());
        assert!(validate_outbound_url("http://169.254.169.254/latest/meta-data", false).is_err());
        assert!(validate_outbound_url("http://169.254.169.254/latest/meta-data", true).is_err());
        assert!(validate_outbound_url("http://[::ffff:169.254.169.254]/", true).is_err());
        assert!(validate_outbound_url("http://100.64.0.1/", false).is_err());
        assert!(validate_outbound_url("http://127.0.0.1:11434", false).is_err());
        assert!(validate_outbound_url("http://127.0.0.1:11434", true).is_ok());
        assert!(validate_outbound_url("http://192.168.1.50:11434", false).is_err());
        assert!(validate_outbound_url("http://192.168.1.50:11434", true).is_ok());
    }
}
