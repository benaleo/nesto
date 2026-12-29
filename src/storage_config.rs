use std::sync::LazyLock;

use axum::http::HeaderMap;
use regex::Regex;

use crate::error::AppError;

static HOST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^br-[a-z0-9-]+\.storage\.c-[0-9]+\.([a-z]{2}(?:-[a-z]+)+-[0-9]+)\.aws\.neon\.tech$",
    )
    .expect("valid pattern")
});

static BUCKET: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9.-]{1,61}[a-z0-9]$").expect("valid pattern"));

const MAX_CREDENTIAL: usize = 256;

// the sdk routes these away from the configured endpoint
const RESERVED_SUFFIXES: [&str; 5] = ["--op-s3", "--x-s3", "--xa-s3", "--ol-s3", "-s3alias"];

pub fn check_endpoint(endpoint: &str, region: &str) -> Result<(), AppError> {
    let rest = endpoint
        .strip_prefix("https://")
        .ok_or(AppError::InvalidStorageConfig)?;
    let host = rest.strip_suffix('/').unwrap_or(rest);
    let caps = HOST.captures(host).ok_or(AppError::InvalidStorageConfig)?;
    (&caps[1] == region)
        .then_some(())
        .ok_or(AppError::InvalidStorageConfig)
}

// no Debug derive: carries secrets
pub struct StorageConfig {
    pub endpoint: String,
    pub access_key_id: String,
    pub secret_access_key: String,
    pub region: String,
    pub bucket: String,
}

impl StorageConfig {
    pub fn from_headers(headers: &HeaderMap) -> Result<Self, AppError> {
        let one = |name: &str| {
            let mut values = headers.get_all(name).iter();
            match (values.next(), values.next()) {
                (Some(v), None) => v
                    .to_str()
                    .ok()
                    .filter(|v| !v.is_empty())
                    .map(str::to_owned)
                    .ok_or(AppError::InvalidStorageConfig),
                _ => Err(AppError::InvalidStorageConfig),
            }
        };
        let config = Self {
            endpoint: one("x-s3-endpoint")?,
            access_key_id: one("x-s3-access-key-id")?,
            secret_access_key: one("x-s3-secret-access-key")?,
            region: one("x-s3-region")?,
            bucket: one("x-s3-bucket")?,
        };
        if config.access_key_id.len() > MAX_CREDENTIAL
            || config.secret_access_key.len() > MAX_CREDENTIAL
            || !BUCKET.is_match(&config.bucket)
            || RESERVED_SUFFIXES.iter().any(|s| config.bucket.ends_with(s))
        {
            return Err(AppError::InvalidStorageConfig);
        }
        check_endpoint(&config.endpoint, &config.region)?;
        Ok(config)
    }
}

#[cfg(test)]
mod tests {
    use axum::http::{HeaderName, HeaderValue};

    use super::*;

    const OK: &str = "https://br-a-b-123.storage.c-2.ap-southeast-1.aws.neon.tech";

    #[test]
    fn only_neon_storage_endpoints_pass() {
        assert!(check_endpoint(OK, "ap-southeast-1").is_ok());
        assert!(check_endpoint(&format!("{OK}/"), "ap-southeast-1").is_ok());
        let host = &OK["https://".len()..];
        for bad in [
            format!("http://{host}"),
            "https://127.0.0.1".into(),
            "https://169.254.169.254".into(),
            "https://[::1]".into(),
            "https://example.com".into(),
            format!("{OK}.evil.example"),
            format!("https://evil.example/{host}"),
            format!("https://user@{host}"),
            format!("https://{host}@evil.example"),
            format!("{OK}:443"),
            format!("{OK}/path"),
            format!("{OK}//"),
            format!("{OK}?a=1"),
            format!("{OK}#a"),
            format!("{OK}."),
            format!("{OK}\n"),
        ] {
            assert!(check_endpoint(&bad, "ap-southeast-1").is_err(), "{bad}");
        }
        assert!(check_endpoint(OK, "us-east-1").is_err());
    }

    fn headers() -> HeaderMap {
        [
            ("x-s3-endpoint", OK),
            ("x-s3-access-key-id", "dummy-id"),
            ("x-s3-secret-access-key", "dummy-secret"),
            ("x-s3-region", "ap-southeast-1"),
            ("x-s3-bucket", "dummy-bucket"),
        ]
        .into_iter()
        .map(|(k, v)| (HeaderName::from_static(k), HeaderValue::from_static(v)))
        .collect()
    }

    fn refused(h: &HeaderMap) -> bool {
        matches!(
            StorageConfig::from_headers(h),
            Err(AppError::InvalidStorageConfig)
        )
    }

    #[test]
    fn every_header_is_required_once() {
        assert!(StorageConfig::from_headers(&headers()).is_ok());
        for name in headers().keys() {
            let mut h = headers();
            h.remove(name);
            assert!(refused(&h), "missing {name}");

            let mut h = headers();
            h.insert(name.clone(), HeaderValue::from_static(""));
            assert!(refused(&h), "empty {name}");

            let mut h = headers();
            let value = h[name].clone();
            h.append(name.clone(), value);
            assert!(refused(&h), "duplicate {name}");
        }
    }

    #[test]
    fn long_credentials_and_bad_buckets_are_refused() {
        for name in ["x-s3-access-key-id", "x-s3-secret-access-key"] {
            let mut h = headers();
            h.insert(name, "a".repeat(256).parse().unwrap());
            assert!(StorageConfig::from_headers(&h).is_ok());
            h.insert(name, "a".repeat(257).parse().unwrap());
            assert!(refused(&h));
        }
        let reserved = RESERVED_SUFFIXES.map(|s| format!("abc{s}"));
        let shapes = ["ab", "Abc", "-abc", "abc-", "a_c", "a/c", &"a".repeat(64)];
        for bad in shapes
            .into_iter()
            .chain(reserved.iter().map(String::as_str))
        {
            let mut h = headers();
            h.insert("x-s3-bucket", bad.parse().unwrap());
            assert!(refused(&h), "{bad}");
        }
    }
}
