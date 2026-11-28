//! Firmware updates from the shared update host (the same format as the
//! ShotStopper's, AcaiaArduinoBLE `FORK.md`, "Updates over Wi-Fi"):
//!
//! ```text
//! <host>/hub/manifest.json      signed, points to the one current image
//! <host>/hub/hub-<version>.bin
//! <host>/hub/dev/...           a test board (setting with a path)
//! ```
//!
//! The manifest is trusted only if its ECDSA P-256 / SHA-256 signature over
//! `product|build|version|file|size|sha256` checks out against the public key
//! compiled into the firmware. The host and the transport are not trusted, so
//! plain HTTP is fine as a fallback. Pure functions; the firmware fetches.

use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};
use p256::pkcs8::DecodePublicKey;
use serde::Deserialize;

/// This product's folder on the update host and the manifest's `product`.
pub const PRODUCT: &str = "hub";

/// `manifest.json`. Unknown fields are ignored.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Manifest {
    pub product: String,
    /// "0.1.36".
    pub version: String,
    /// The version as a number ([`build_number`]); the only thing compared.
    pub build: u32,
    pub file: String,
    pub size: u64,
    pub sha256: String,
    /// Hex of the DER signature.
    pub sig: String,
    /// Not signed.
    #[serde(default)]
    pub notes: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rejected {
    Json(String),
    WrongProduct,
    /// `file` is not a plain file name.
    BadFile,
    BadSha256,
    BadSignature,
}

impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Rejected::Json(e) => write!(f, "manifest: {e}"),
            Rejected::WrongProduct => f.write_str("manifest is for another product"),
            Rejected::BadFile => f.write_str("manifest file name not allowed"),
            Rejected::BadSha256 => f.write_str("manifest sha256 malformed"),
            Rejected::BadSignature => f.write_str("manifest signature does not verify"),
        }
    }
}

impl Manifest {
    /// What the signature covers, exactly as `tools/ota-release.sh` builds it.
    pub fn signed_message(&self) -> String {
        format!("{}|{}|{}|{}|{}|{}", self.product, self.build, self.version, self.file, self.size, self.sha256)
    }

    /// Parse and verify against `public_key_pem` (SubjectPublicKeyInfo PEM).
    pub fn verified(json: &[u8], public_key_pem: &str) -> Result<Manifest, Rejected> {
        let m: Manifest = serde_json::from_slice(json).map_err(|e| Rejected::Json(e.to_string()))?;
        if m.product != PRODUCT {
            return Err(Rejected::WrongProduct);
        }
        if !file_name_ok(&m.file) {
            return Err(Rejected::BadFile);
        }
        if m.sha256.len() != 64 || !m.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Rejected::BadSha256);
        }
        let key = VerifyingKey::from_public_key_pem(public_key_pem).map_err(|_| Rejected::BadSignature)?;
        let der = hex(&m.sig).ok_or(Rejected::BadSignature)?;
        let sig = Signature::from_der(&der).map_err(|_| Rejected::BadSignature)?;
        key.verify(m.signed_message().as_bytes(), &sig).map_err(|_| Rejected::BadSignature)?;
        Ok(m)
    }
}

/// `[A-Za-z0-9._-]`, not empty, not `.` or `..`.
pub fn file_name_ok(f: &str) -> bool {
    !f.is_empty() && f != "." && f != ".." && f.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn hex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

/// Install only a higher build, and never one that was rolled back once.
/// The build must be the version's number ([`build_number`]): a release
/// script that computed it differently would confuse the rollback check.
pub fn wanted(m: &Manifest, running: u32, blocked: Option<u32>) -> bool {
    build_number(&m.version) == Some(m.build) && m.build > running && Some(m.build) != blocked
}

/// The build number of a version, so nobody has to count builds: the three
/// parts, three digits each. "0.1.36" -> 1036, "3.3.2" -> 3003002. One
/// version is published once; a new image is a new version. The same rule is
/// in `tools/ota-release.sh`. Builds up to 0.1.35 were counted by hand (up to
/// 36), all lower than any number from here.
pub fn build_number(version: &str) -> Option<u32> {
    let mut parts = version.split('.').map(|p| p.parse::<u32>().ok().filter(|n| *n <= 999));
    let (major, minor, patch) = (parts.next()??, parts.next()??, parts.next()??);
    if parts.next().is_some() || major > 4000 {
        return None;
    }
    Some((major * 1000 + minor) * 1000 + patch)
}

/// The version a build number stands for (logs: a blocked build).
pub fn version_of(build: u32) -> String {
    format!("{}.{}.{}", build / 1_000_000, build / 1000 % 1000, build % 1000)
}

/// URLs to try for `file` from the update setting: a bare host
/// ("https://updates.example.com") means this product's folder on it
/// (`/hub/`), a URL with a path is the folder itself
/// ("https://updates.example.com/hub/dev" for a test board). HTTPS first,
/// then plain HTTP; a setting given as `http://` is only tried that way.
pub fn urls(setting: &str, file: &str) -> Vec<String> {
    let s = setting.trim();
    let (plain_only, rest) = match s.split_once("://") {
        Some((scheme, r)) => (scheme == "http", r),
        None => (false, s),
    };
    let rest = rest.trim_end_matches('/');
    if rest.is_empty() {
        return vec![];
    }
    let dir = if rest.contains('/') { rest.to_string() } else { format!("{rest}/{PRODUCT}") };
    if plain_only {
        vec![format!("http://{dir}/{file}")]
    } else {
        vec![format!("https://{dir}/{file}"), format!("http://{dir}/{file}")]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A throwaway test key (not the release key) and a signature made with
    /// `openssl dgst -sha256 -sign`, as `tools/ota-release.sh` does.
    const TEST_KEY: &str = "-----BEGIN PUBLIC KEY-----
MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEz7xv8kfVJzNcFNlyG1VvNFNMNKj1
vIWNNMMe9l2wohmbT5RjB4OcBGjpl6UlBNGCAgf988npCyB3f47MXckPOQ==
-----END PUBLIC KEY-----
";
    const SHA: &str = "2d711642b726b04401627ca9fbac32f5c8530fb1903cc4db02258717921a4881";
    const SIG: &str = "30460221008f033f0ac495a58dd04468f0757723a4107e83b2047e10fbfacb202f011abae00221009457b7d7c6ff7bee7d204f6744d2270bd4819fb4ca786907f2a3574e4b1c0c88";

    fn json(version: &str, file: &str, sig: &str) -> String {
        format!(
            r#"{{"product":"hub","version":"{version}","build":7,"file":"{file}","size":1234567,"sha256":"{SHA}","sig":"{sig}","notes":"Faster wake","extra":1}}"#
        )
    }

    #[test]
    fn a_signed_manifest_verifies() {
        let m = Manifest::verified(json("0.3.2", "hub-7.bin", SIG).as_bytes(), TEST_KEY).unwrap();
        assert_eq!((m.build, m.version.as_str(), m.notes.as_str()), (7, "0.3.2", "Faster wake"));
        assert_eq!(m.signed_message(), format!("hub|7|0.3.2|hub-7.bin|1234567|{SHA}"));
    }

    #[test]
    fn any_change_breaks_the_signature() {
        let bad = |j: String| Manifest::verified(j.as_bytes(), TEST_KEY);
        assert_eq!(bad(json("0.3.3", "hub-7.bin", SIG)), Err(Rejected::BadSignature));
        assert_eq!(bad(json("0.3.2", "hub-8.bin", SIG)), Err(Rejected::BadSignature));
        assert_eq!(bad(json("0.3.2", "hub-7.bin", &SIG.replace("8f03", "8f04"))), Err(Rejected::BadSignature));
        assert_eq!(bad(json("0.3.2", "hub-7.bin", "zz")), Err(Rejected::BadSignature));
        assert_eq!(bad(json("0.3.2", "../hub-7.bin", SIG)), Err(Rejected::BadFile));
        assert_eq!(bad(json("0.3.2", "hub-7.bin", SIG).replace("\"hub\"", "\"shotstopper\"")), Err(Rejected::WrongProduct));
        assert!(matches!(bad("{}".into()), Err(Rejected::Json(_))));
    }

    #[test]
    fn a_manifest_from_the_release_script_verifies_with_the_release_key() {
        let json = include_bytes!("../tests/fixtures/hub-manifest-1.json");
        let m = Manifest::verified(json, include_str!("../../keys/hub-ota.pub.pem")).unwrap();
        assert_eq!((m.build, m.file.as_str()), (1, "hub-1.bin"));
    }

    #[test]
    fn build_numbers_follow_the_version() {
        assert_eq!(build_number("0.1.36"), Some(1036));
        assert_eq!(build_number("3.3.2"), Some(3003002));
        assert_eq!(build_number("1.0.0"), Some(1000000));
        assert!(build_number("0.1.36").unwrap() > 36, "above the hand-counted builds");
        assert!(build_number("0.9.999") < build_number("0.10.0"));
        for bad in ["", "0.1", "0.1.2.3", "0.1.x", "0.1.1000", "0.1.36-dev", "4001.0.0"] {
            assert_eq!(build_number(bad), None, "{bad}");
        }
        assert_eq!(version_of(1036), "0.1.36");
        assert_eq!(version_of(36), "0.0.36");
    }

    #[test]
    fn only_higher_builds_never_a_blocked_one() {
        let mut m = Manifest::verified(json("0.3.2", "hub-7.bin", SIG).as_bytes(), TEST_KEY).unwrap();
        assert!(!wanted(&m, 6, None), "build 7 is not the number of 0.3.2");
        m.build = 3002;
        assert!(wanted(&m, 36, None));
        assert!(!wanted(&m, 3002, None));
        assert!(!wanted(&m, 3003, None));
        assert!(!wanted(&m, 36, Some(3002)));
        assert!(wanted(&m, 36, Some(1035)));
    }

    #[test]
    fn file_names_are_plain() {
        assert!(file_name_ok("hub-12.bin"));
        for f in ["", ".", "..", "a/b", "http://x/y.bin", "a b"] {
            assert!(!file_name_ok(f), "{f}");
        }
    }

    #[test]
    fn https_first_then_http() {
        let both = vec!["https://u.example/hub/manifest.json".to_string(), "http://u.example/hub/manifest.json".to_string()];
        assert_eq!(urls("https://u.example/", "manifest.json"), both);
        assert_eq!(urls("u.example", "manifest.json"), both);
        assert_eq!(urls("http://10.0.0.2:8080", "hub-7.bin"), vec!["http://10.0.0.2:8080/hub/hub-7.bin".to_string()]);
        assert!(urls(" ", "manifest.json").is_empty());
        assert!(urls("https://", "manifest.json").is_empty());
    }

    #[test]
    fn a_path_is_the_folder_itself() {
        let dev = vec!["https://u.example/hub/dev/manifest.json".to_string(), "http://u.example/hub/dev/manifest.json".to_string()];
        assert_eq!(urls("https://u.example/hub/dev/", "manifest.json"), dev);
        assert_eq!(urls("u.example/hub/dev", "manifest.json"), dev);
        assert_eq!(urls("http://10.0.0.2:8080/hub/dev", "hub-7.bin"), vec!["http://10.0.0.2:8080/hub/dev/hub-7.bin".to_string()]);
    }
}
