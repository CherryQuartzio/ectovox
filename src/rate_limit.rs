use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::http::HeaderMap;

/// Parse a trusted proxy entry as an exact IP address or CIDR prefix (e.g. `172.16.0.0/12`).
pub fn parse_ip_or_cidr(raw: &str) -> Option<(IpAddr, u8)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some((ip_part, prefix_part)) = trimmed.split_once('/') {
        let ip: IpAddr = ip_part.trim().parse().ok()?;
        let max_bits = if ip.is_ipv4() { 32 } else { 128 };
        let prefix: u8 = prefix_part.trim().parse().ok()?;
        if prefix <= max_bits {
            Some((ip, prefix))
        } else {
            None
        }
    } else {
        let ip: IpAddr = trimmed.parse().ok()?;
        let prefix = if ip.is_ipv4() { 32 } else { 128 };
        Some((ip, prefix))
    }
}

fn normalize_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6
            .to_ipv4_mapped()
            .map(IpAddr::V4)
            .unwrap_or(IpAddr::V6(v6)),
        v4 => v4,
    }
}

fn parse_forwarded_ip(raw: &str) -> Option<IpAddr> {
    let trimmed = raw.trim();
    if let Ok(ip) = trimmed.parse::<IpAddr>() {
        return Some(normalize_ip(ip));
    }
    if let Ok(sock) = trimmed.parse::<std::net::SocketAddr>() {
        return Some(normalize_ip(sock.ip()));
    }
    None
}

fn ip_matches_cidr(ip: IpAddr, net: IpAddr, prefix: u8) -> bool {
    let ip = normalize_ip(ip);
    let net = normalize_ip(net);
    match (ip, net) {
        (IpAddr::V4(a), IpAddr::V4(b)) => {
            if prefix == 0 {
                return true;
            }
            let mask = u32::MAX << (32 - prefix);
            (u32::from(a) & mask) == (u32::from(b) & mask)
        }
        (IpAddr::V6(a), IpAddr::V6(b)) => {
            if prefix == 0 {
                return true;
            }
            let mask = u128::MAX << (128 - prefix);
            (u128::from(a) & mask) == (u128::from(b) & mask)
        }
        _ => false,
    }
}

fn is_trusted_proxy(ip: IpAddr, trusted_proxies: &[String]) -> bool {
    trusted_proxies.iter().any(|entry| {
        parse_ip_or_cidr(entry).is_some_and(|(net, prefix)| ip_matches_cidr(ip, net, prefix))
    })
}

/// Extract the client IP while only trusting forwarded headers from explicitly
/// configured reverse proxies (`trusted_proxies`).
///
/// Walks combined `X-Forwarded-For` values from **right to left**, skipping trusted proxies
/// and stopping at the first unparseable token so spoofed leftmost entries are never exposed.
pub fn resolve_client_ip(
    peer_ip: Option<IpAddr>,
    headers: &HeaderMap,
    trusted_proxies: &[String],
) -> IpAddr {
    let fallback = IpAddr::from([127, 0, 0, 1]);
    let peer = normalize_ip(peer_ip.unwrap_or(fallback));

    if trusted_proxies.is_empty() || !is_trusted_proxy(peer, trusted_proxies) {
        return peer;
    }

    let mut raw_entries: Vec<&str> = Vec::new();
    for header_val in headers.get_all("x-forwarded-for") {
        if let Ok(text) = header_val.to_str() {
            for part in text.split(',') {
                let t = part.trim();
                if !t.is_empty() {
                    raw_entries.push(t);
                }
            }
        }
    }

    if !raw_entries.is_empty() {
        for raw in raw_entries.into_iter().rev() {
            let Some(ip) = parse_forwarded_ip(raw) else {
                // Stop immediately on malformed entries instead of falling through to attacker input.
                return peer;
            };
            if !is_trusted_proxy(ip, trusted_proxies) {
                return ip;
            }
        }
        return peer;
    }

    if let Some(real_ip) = headers.get("x-real-ip").and_then(|v| v.to_str().ok())
        && let Some(ip) = parse_forwarded_ip(real_ip)
    {
        return ip;
    }

    peer
}

struct WindowEntry {
    count: u32,
    window_start: Instant,
}

/// Lightweight dynamic fixed-window rate limiter keyed by client IP.
/// Reads limits at request time so admin setting changes take effect immediately without restart.
#[derive(Clone, Default)]
pub struct DynamicRateLimiter {
    min_buckets: Arc<Mutex<HashMap<IpAddr, WindowEntry>>>,
    day_buckets: Arc<Mutex<HashMap<IpAddr, WindowEntry>>>,
}

impl DynamicRateLimiter {
    /// Check and consume one quota slot (`Ok(())` or `Err(retry_after_secs)`).
    pub fn check(&self, ip: IpAddr, per_min: u32, per_day: u32) -> Result<(), u64> {
        self.check_window(
            &self.min_buckets,
            ip,
            per_min,
            Duration::from_secs(60),
            true,
        )?;
        self.check_window(
            &self.day_buckets,
            ip,
            per_day,
            Duration::from_secs(86_400),
            true,
        )?;
        Ok(())
    }

    /// Check whether an IP is currently blocked due to failed attempts (without consuming a slot).
    pub fn check_failures(&self, ip: IpAddr, per_min: u32, per_15min: u32) -> Result<(), u64> {
        self.check_window(
            &self.min_buckets,
            ip,
            per_min,
            Duration::from_secs(60),
            false,
        )?;
        self.check_window(
            &self.day_buckets,
            ip,
            per_15min,
            Duration::from_secs(900),
            false,
        )?;
        Ok(())
    }

    /// Record a failed login attempt against the IP.
    pub fn record_failure(&self, ip: IpAddr) {
        let now = Instant::now();
        for (map_arc, window) in [
            (&self.min_buckets, Duration::from_secs(60)),
            (&self.day_buckets, Duration::from_secs(900)),
        ] {
            let mut map = map_arc.lock().unwrap_or_else(|e| e.into_inner());
            prune_if_large(&mut map, now, window);
            let entry = map.entry(ip).or_insert(WindowEntry {
                count: 0,
                window_start: now,
            });
            if now.duration_since(entry.window_start) >= window {
                entry.count = 0;
                entry.window_start = now;
            }
            entry.count = entry.count.saturating_add(1);
        }
    }

    /// Clear recorded failures after a successful login.
    pub fn clear_failures(&self, ip: IpAddr) {
        self.min_buckets
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&ip);
        self.day_buckets
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&ip);
    }

    fn check_window(
        &self,
        map_arc: &Arc<Mutex<HashMap<IpAddr, WindowEntry>>>,
        ip: IpAddr,
        limit: u32,
        window: Duration,
        consume: bool,
    ) -> Result<(), u64> {
        if limit == 0 {
            return Ok(());
        }
        let now = Instant::now();
        let mut map = map_arc.lock().unwrap_or_else(|e| e.into_inner());
        prune_if_large(&mut map, now, window);
        let entry = map.entry(ip).or_insert(WindowEntry {
            count: 0,
            window_start: now,
        });
        let elapsed = now.duration_since(entry.window_start);
        if elapsed >= window {
            entry.count = 0;
            entry.window_start = now;
        }
        if entry.count >= limit {
            let remaining = window.saturating_sub(elapsed);
            return Err(remaining.as_secs().max(1));
        }
        if consume {
            entry.count += 1;
        }
        Ok(())
    }
}

fn prune_if_large(map: &mut HashMap<IpAddr, WindowEntry>, now: Instant, window: Duration) {
    if map.len() > 4096 {
        map.retain(|_, v| now.duration_since(v.window_start) < window);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn walks_xff_right_to_left_and_supports_cidr() {
        let mut headers = HeaderMap::new();
        // Attacker spoofed "1.1.1.1", proxy appended real client "203.0.113.9".
        headers.insert(
            "x-forwarded-for",
            HeaderValue::from_static("1.1.1.1, 203.0.113.9"),
        );
        let peer = IpAddr::from([172, 17, 0, 2]);
        assert_eq!(resolve_client_ip(Some(peer), &headers, &[]), peer);
        assert_eq!(
            resolve_client_ip(Some(peer), &headers, &["172.17.0.0/16".into()]),
            IpAddr::from([203, 0, 113, 9])
        );
    }

    #[test]
    fn enforces_minute_and_day_limits() {
        let lim = DynamicRateLimiter::default();
        let ip = IpAddr::from([203, 0, 113, 1]);
        assert!(lim.check(ip, 2, 3).is_ok());
        assert!(lim.check(ip, 2, 3).is_ok());
        assert!(lim.check(ip, 2, 3).is_err());
    }

    #[test]
    fn failure_only_login_limiter_clears_on_success() {
        let lim = DynamicRateLimiter::default();
        let ip = IpAddr::from([198, 51, 100, 7]);
        lim.record_failure(ip);
        lim.record_failure(ip);
        assert!(lim.check_failures(ip, 2, 10).is_err());
        lim.clear_failures(ip);
        assert!(lim.check_failures(ip, 2, 10).is_ok());
    }
}
