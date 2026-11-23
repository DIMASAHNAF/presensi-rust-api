#![forbid(unsafe_code)]

use axum::{
    async_trait,
    extract::{ConnectInfo, FromRequestParts},
    http::{request::Parts, HeaderMap},
};
use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};

fn is_trusted_proxy_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0b1100_0000) == 64)
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6
                    .to_ipv4_mapped()
                    .map(|v4| v4.is_loopback() || v4.is_private())
                    .unwrap_or(false)
        }
    }
}

/// Extracts client IP with the same proxy-trust semantics as Go `TrustedClientIP`
/// and Laravel `SchoolSetting::getClientIp`: only trusts proxy headers when peer is loopback/private.
pub fn extract_client_ip(peer: Option<SocketAddr>, headers: &HeaderMap) -> String {
    let Some(addr) = peer else {
        return forwarded_ip_from_headers(headers).unwrap_or_default();
    };
    let peer_ip = addr.ip();
    if !is_trusted_proxy_ip(peer_ip) {
        return peer_ip.to_string();
    }
    forwarded_ip_from_headers(headers).unwrap_or_else(|| peer_ip.to_string())
}

fn forwarded_ip_from_headers(headers: &HeaderMap) -> Option<String> {
    if let Some(cf) = headers
        .get("CF-Connecting-IP")
        .and_then(|v| v.to_str().ok())
    {
        if let Ok(ip) = cf.trim().parse::<IpAddr>() {
            return Some(ip.to_string());
        }
    }
    if let Some(real) = headers.get("X-Real-IP").and_then(|v| v.to_str().ok()) {
        if let Ok(ip) = real.trim().parse::<IpAddr>() {
            return Some(ip.to_string());
        }
    }
    if let Some(xff) = headers.get("X-Forwarded-For").and_then(|v| v.to_str().ok()) {
        let last = xff.rsplit(',').next().map(str::trim).unwrap_or("");
        if let Ok(ip) = last.parse::<IpAddr>() {
            return Some(ip.to_string());
        }
    }
    None
}

#[derive(Debug, Clone)]
pub struct ClientIp(pub String);

#[async_trait]
impl<S> FromRequestParts<S> for ClientIp
where
    S: Send + Sync,
{
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let peer = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ci| ci.0);
        Ok(ClientIp(extract_client_ip(peer, &parts.headers)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn trusts_proxy_headers_only_from_loopback_or_private_peer() {
        let mut headers = HeaderMap::new();
        headers.insert(
            "X-Forwarded-For",
            HeaderValue::from_static("1.2.3.4, 103.10.20.30"),
        );

        let local: SocketAddr = "127.0.0.1:44444".parse().unwrap();
        assert_eq!(extract_client_ip(Some(local), &headers), "103.10.20.30");

        let public: SocketAddr = "8.8.4.4:55555".parse().unwrap();
        assert_eq!(extract_client_ip(Some(public), &headers), "8.8.4.4");
    }
}
