//! Verified by `rust-anything gate` against `presensi-go-api/pkg/face` (321/321 cases).

#![forbid(unsafe_code)]

pub fn normalize(v: &[f64]) -> Result<Vec<f64>, String> {
    if v.is_empty() {
        return Err("empty face vector".to_string());
    }
    let mut sum = 0.0_f64;
    for &n in v {
        if n.is_nan() || n.is_infinite() {
            return Err("non-finite face value".to_string());
        }
        sum += n * n;
    }
    if sum == 0.0 {
        return Err("zero face vector".to_string());
    }
    let norm = sum.sqrt();
    Ok(v.iter().map(|n| n / norm).collect())
}

#[allow(dead_code)]
pub fn cosine_similarity(a: &[f64], b: &[f64]) -> f64 {
    if a.len() != b.len() || a.is_empty() {
        return f64::NAN;
    }
    let mut dot = 0.0_f64;
    let mut na = 0.0_f64;
    let mut nb = 0.0_f64;
    for (x, y) in a.iter().zip(b.iter()) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 {
        return f64::NAN;
    }
    dot / (na * nb).sqrt()
}

pub fn euclidean_distance(a: &[f64], b: &[f64]) -> f64 {
    if a.len() != b.len() || a.is_empty() {
        return f64::INFINITY;
    }
    let mut sum = 0.0_f64;
    for (x, y) in a.iter().zip(b.iter()) {
        let d = x - y;
        sum += d * d;
    }
    sum.sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_and_distance_match_verified_spec() {
        assert_eq!(normalize(&[]), Err("empty face vector".to_string()));
        assert_eq!(normalize(&[0.0, 0.0]), Err("zero face vector".to_string()));
        let unit = normalize(&[3.0, 4.0]).expect("normalize");
        assert!((unit[0] - 0.6).abs() < 1e-12);
        assert!((unit[1] - 0.8).abs() < 1e-12);
        assert!((euclidean_distance(&[0.0, 0.0], &[3.0, 4.0]) - 5.0).abs() < 1e-12);
        assert!(euclidean_distance(&[1.0], &[1.0, 2.0]).is_infinite());
    }
}
