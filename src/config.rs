use std::ffi::OsString;
use std::fmt;

pub const MAX_UPLOAD_CEILING: usize = 104_857_600;
pub const DEFAULT_MAX_UPLOAD_BYTES: usize = 10_485_760;
pub const DEFAULT_PORT: u16 = 10_000;

#[derive(Debug, PartialEq)]
pub enum ConfigError {
    Hash,
    MaxUploadBytes,
    Port,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Hash => "NESTO_API_KEY_HASH must be set to 64 lowercase hex characters",
            Self::MaxUploadBytes => {
                "MAX_UPLOAD_BYTES must be a number of bytes from 1 to 104857600"
            }
            Self::Port => "PORT must be a number from 1 to 65535",
        })
    }
}

pub struct Config {
    pub key_hash: [u8; 32],
    pub max_upload_bytes: usize,
    pub port: u16,
}

impl Config {
    pub fn from_lookup(get: impl Fn(&str) -> Option<OsString>) -> Result<Self, ConfigError> {
        // empty counts as unset; non-unicode is a bad value
        let read = |name: &str, err: ConfigError| match get(name) {
            Some(v) if !v.is_empty() => v.into_string().map(Some).map_err(|_| err),
            _ => Ok(None),
        };
        let hash = read("NESTO_API_KEY_HASH", ConfigError::Hash)?;
        let max_upload_bytes = match read("MAX_UPLOAD_BYTES", ConfigError::MaxUploadBytes)? {
            None => DEFAULT_MAX_UPLOAD_BYTES,
            Some(v) => v
                .parse()
                .ok()
                .filter(|&n| n > 0 && n <= MAX_UPLOAD_CEILING)
                .ok_or(ConfigError::MaxUploadBytes)?,
        };
        let port = match read("PORT", ConfigError::Port)? {
            None => DEFAULT_PORT,
            Some(v) => v.parse().ok().filter(|&n| n > 0).ok_or(ConfigError::Port)?,
        };
        Ok(Self {
            key_hash: parse_hash(hash.as_deref())?,
            max_upload_bytes,
            port,
        })
    }
}

pub fn parse_hash(v: Option<&str>) -> Result<[u8; 32], ConfigError> {
    let v = v.ok_or(ConfigError::Hash)?;
    if v.len() != 64 || !v.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(ConfigError::Hash);
    }
    let mut out = [0; 32];
    hex::decode_to_slice(v, &mut out).map_err(|_| ConfigError::Hash)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(pairs: &[(&str, &str)]) -> Result<Config, ConfigError> {
        Config::from_lookup(|name| {
            pairs
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.into())
        })
    }

    #[test]
    fn a_bad_hash_is_refused() {
        let upper = "A".repeat(64);
        let not_hex = "g".repeat(64);
        for bad in [None, Some(""), Some("abc"), Some(&*upper), Some(&*not_hex)] {
            assert!(parse_hash(bad).is_err());
        }
        assert!(parse_hash(Some(&"0a".repeat(32))).is_ok());
    }

    #[test]
    fn defaults_and_bad_numbers() {
        let hash = "0".repeat(64);
        let h = ("NESTO_API_KEY_HASH", hash.as_str());
        let c = load(&[h]).ok().unwrap();
        assert_eq!((c.max_upload_bytes, c.port), (10_485_760, 10_000));
        let c = load(&[h, ("MAX_UPLOAD_BYTES", "5"), ("PORT", "80")])
            .ok()
            .unwrap();
        assert_eq!((c.max_upload_bytes, c.port), (5, 80));
        assert!(load(&[h, ("MAX_UPLOAD_BYTES", "104857600")]).is_ok());
        for bad in ["0", "-1", "10MB", "104857601", "99999999999999999999999"] {
            let got = load(&[h, ("MAX_UPLOAD_BYTES", bad)]);
            assert_eq!(got.err(), Some(ConfigError::MaxUploadBytes), "{bad}");
        }
        for bad in ["0", "65536", "x"] {
            assert_eq!(load(&[h, ("PORT", bad)]).err(), Some(ConfigError::Port));
        }
        assert_eq!(load(&[]).err(), Some(ConfigError::Hash));
    }
}
