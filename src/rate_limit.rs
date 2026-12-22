use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::http::HeaderMap;

/// Extract the client IP while only trusting forwarded headers from explicitly
/// configured reverse proxies (`trusted_proxies`).
pub fn resolve_client_ip(
    peer_ip: Option<IpAddr>,
    headers: &HeaderMap,
    trusted_proxies: &[String],
) -> IpAddr {
    let fallback = IpAddr::from([127, 0, 0, 1]);
    let peer = peer_ip.unwrap_or(fallback);

    let peer_is_trusted = !trusted_proxies.is_empty()
        && trusted_proxies.iter().any(|entry| {
            entry
                .trim()
                .parse::<IpAddr>()
                .is_ok_and(|trusted| trusted == peer)
        });

    if peer_is_trusted {
        if let Some(xff) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok())
            && let Some(first) = xff.split(',').next()
            && let Ok(ip) = first.trim().parse::<IpAddr>()
        {
            return ip;
        }
        if let Some(real_ip) = headers.get("x-real-ip").and_then(|v| v.to_str().ok())
            && let Ok(ip) = real_ip.trim().parse::<IpAddr>()
        {
            return ip;
        }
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
    /// Returns `Ok(())` if the request is allowed, or `Err(retry_after_secs)` if limited.
    pub fn check(&self, ip: IpAddr, per_min: u32, per_day: u32) -> Result<(), u64> {
        let now = Instant::now();

        if per_min > 0 {
            let mut map = self.min_buckets.lock().unwrap_or_else(|e| e.into_inner());
            prune_if_large(&mut map, now, Duration::from_secs(60));
            let entry = map.entry(ip).or_insert(WindowEntry {
                count: 0,
                window_start: now,
            });
            let elapsed = now.duration_since(entry.window_start);
            if elapsed >= Duration::from_secs(60) {
                entry.count = 0;
                entry.window_start = now;
            }
            if entry.count >= per_min {
                let remaining = Duration::from_secs(60).saturating_sub(elapsed);
                return Err(remaining.as_secs().max(1));
            }
            entry.count += 1;
        }

        if per_day > 0 {
            let mut map = self.day_buckets.lock().unwrap_or_else(|e| e.into_inner());
            prune_if_large(&mut map, now, Duration::from_secs(86_400));
            let entry = map.entry(ip).or_insert(WindowEntry {
                count: 0,
                window_start: now,
            });
            let elapsed = now.duration_since(entry.window_start);
            if elapsed >= Duration::from_secs(86_400) {
                entry.count = 0;
                entry.window_start = now;
            }
            if entry.count >= per_day {
                let remaining = Duration::from_secs(86_400).saturating_sub(elapsed);
                return Err(remaining.as_secs().max(1));
            }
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
    fn ignores_spoofed_xff_from_untrusted_peer() {
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", HeaderValue::from_static("1.2.3.4"));
        let peer = IpAddr::from([10, 0, 0, 5]);
        assert_eq!(resolve_client_ip(Some(peer), &headers, &[]), peer);
        assert_eq!(
            resolve_client_ip(Some(peer), &headers, &["10.0.0.5".into()]),
            IpAddr::from([1, 2, 3, 4])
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
}
