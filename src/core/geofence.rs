//! Verified by `rust-anything gate` against `presensi-go-api/pkg/geofence` (1163/1163 cases).

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use std::f64::consts::PI;
use std::net::{IpAddr, Ipv6Addr};

const EARTH_RADIUS_METERS: f64 = 6_371_000.0;
const METERS_PER_DEG_LAT: f64 = 110_574.0;
pub const POLYGON_EDGE_TOLERANCE_METERS: f64 = 5.0;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct Point {
    pub lat: f64,
    pub lng: f64,
}

pub fn valid_coordinates(lat: f64, lng: f64) -> bool {
    lat.is_finite()
        && lng.is_finite()
        && (-90.0..=90.0).contains(&lat)
        && (-180.0..=180.0).contains(&lng)
}

pub fn indonesia_coordinates_in_range(lat: f64, lng: f64) -> bool {
    valid_coordinates(lat, lng) && (-11.5..=6.5).contains(&lat) && (94.5..=141.5).contains(&lng)
}

pub fn haversine(lat1: f64, lng1: f64, lat2: f64, lng2: f64) -> f64 {
    let r1 = lat1 * PI / 180.0;
    let r2 = lat2 * PI / 180.0;
    let d_lat = (lat2 - lat1) * PI / 180.0;
    let d_lng = (lng2 - lng1) * PI / 180.0;
    let a = (d_lat / 2.0).sin().powi(2) + r1.cos() * r2.cos() * (d_lng / 2.0).sin().powi(2);
    2.0 * EARTH_RADIUS_METERS * a.sqrt().atan2((1.0 - a).sqrt())
}

pub fn in_polygon(lat: f64, lng: f64, polygon: &[Point]) -> bool {
    if polygon.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = polygon.len() - 1;
    for (i, a) in polygon.iter().enumerate() {
        let b = polygon[j];
        if ((a.lat > lat) != (b.lat > lat))
            && lng < (b.lng - a.lng) * (lat - a.lat) / (b.lat - a.lat) + a.lng
        {
            inside = !inside;
        }
        j = i;
    }
    inside
}

pub fn distance_to_polygon_edge(lat: f64, lng: f64, polygon: &[Point]) -> f64 {
    if polygon.len() < 2 {
        return 0.0;
    }
    let meters_per_deg_lng = 111_320.0 * (lat * PI / 180.0).cos();
    let mut best = f64::MAX;
    for i in 0..polygon.len() {
        let p1 = polygon[i];
        let p2 = polygon[(i + 1) % polygon.len()];
        let x1 = (p1.lng - lng) * meters_per_deg_lng;
        let y1 = (p1.lat - lat) * METERS_PER_DEG_LAT;
        let x2 = (p2.lng - lng) * meters_per_deg_lng;
        let y2 = (p2.lat - lat) * METERS_PER_DEG_LAT;
        let dx = x2 - x1;
        let dy = y2 - y1;
        let length_sq = dx * dx + dy * dy;
        let distance = if length_sq <= 0.0001 {
            (x1 * x1 + y1 * y1).sqrt()
        } else {
            let t = (-(x1 * dx + y1 * dy) / length_sq).clamp(0.0, 1.0);
            let px = x1 + t * dx;
            let py = y1 + t * dy;
            (px * px + py * py).sqrt()
        };
        if distance < best {
            best = distance;
        }
    }
    best
}

pub fn allowed(active: bool, mocked: bool, distance: f64, radius: f64) -> bool {
    !active || (!mocked && distance <= radius)
}

fn to_v4_if_mapped(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(v4) => IpAddr::V4(v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6(v6),
        },
    }
}

fn parse_ip(raw: &str) -> Option<IpAddr> {
    raw.parse::<IpAddr>().ok().map(to_v4_if_mapped)
}

fn cidr_contains(entry: &str, ip: IpAddr) -> Option<bool> {
    let (addr_str, prefix_str) = entry.split_once('/')?;
    if prefix_str.is_empty() || !prefix_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let prefix: u32 = prefix_str.parse().ok()?;
    let raw_net: IpAddr = addr_str.parse().ok()?;
    match raw_net {
        IpAddr::V4(net_v4) => {
            if prefix > 32 {
                return None;
            }
            match ip {
                IpAddr::V4(ip_v4) => {
                    let mask = if prefix == 0 {
                        0u32
                    } else {
                        u32::MAX << (32 - prefix)
                    };
                    Some((u32::from(ip_v4) & mask) == (u32::from(net_v4) & mask))
                }
                IpAddr::V6(_) => Some(false),
            }
        }
        IpAddr::V6(net_v6) => {
            if prefix > 128 {
                return None;
            }
            let ip_v6: Ipv6Addr = match ip {
                IpAddr::V6(v6) => v6,
                IpAddr::V4(v4) => v4.to_ipv6_mapped(),
            };
            let mask = if prefix == 0 {
                0u128
            } else {
                u128::MAX << (128 - prefix)
            };
            Some((u128::from(ip_v6) & mask) == (u128::from(net_v6) & mask))
        }
    }
}

pub fn network_allowed(active: bool, client_ip: &str, allowed: &str) -> bool {
    if !active {
        return true;
    }
    ip_matches_list(client_ip, allowed)
}

/// Strictly checks whether `client_ip` matches an entry in `allowed` (used for school WiFi verification).
pub fn ip_matches_list(client_ip: &str, allowed: &str) -> bool {
    let Some(ip) = parse_ip(client_ip.trim()) else {
        return false;
    };
    for raw in allowed.split([',', ';', '\n', ' ']) {
        let entry = raw.trim();
        if entry.is_empty() {
            continue;
        }
        if let Some(matched) = cidr_contains(entry, ip) {
            if matched {
                return true;
            }
            continue;
        }
        if let Some(candidate) = parse_ip(entry) {
            if candidate == ip {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polygon_edge_tolerance_and_wifi_matching() {
        let poly = [
            Point {
                lat: 3.585,
                lng: 98.880,
            },
            Point {
                lat: 3.585,
                lng: 98.883,
            },
            Point {
                lat: 3.587,
                lng: 98.883,
            },
            Point {
                lat: 3.587,
                lng: 98.880,
            },
        ];
        assert!(in_polygon(3.586, 98.8815, &poly));
        assert!(!in_polygon(3.58703, 98.8815, &poly));
        assert!(distance_to_polygon_edge(3.58703, 98.8815, &poly) <= POLYGON_EDGE_TOLERANCE_METERS);
        assert!(network_allowed(true, "10.10.2.5", "10.10.0.0/16"));
        assert!(!network_allowed(true, "192.168.1.5", "10.10.0.0/16"));
        assert!(indonesia_coordinates_in_range(3.586138, 98.881361));
        assert!(!indonesia_coordinates_in_range(35.0, 139.0));
    }
}
