//! Fetch a desktop archive only after re-checking the signed manifest.
//! The browser link in a manifest never determines the download origin.
use std::io::Read as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Deserialize;
use sha2::{Digest as _, Sha256};
use ureq::http::{Response, StatusCode, Uri};

use super::signature::{self, PublicKey};
use super::{CheckError, DEFAULT_MANIFEST_URL, Outcome};
use DownloadError::{Cancelled, Invalid, Network, Unsupported};

const MAX_PACKAGE_BYTES: u64 = 128 * 1024 * 1024;
const PACKAGE_TIMEOUT: Duration = Duration::from_secs(300);
const GITHUB_DOWNLOAD: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases/download/");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DownloadError {
    Cancelled,
    Network,
    Invalid,
    Unsupported,
}

fn active(cancelled: &AtomicBool) -> Result<(), DownloadError> {
    if cancelled.load(Ordering::Acquire) {
        Err(Cancelled)
    } else {
        Ok(())
    }
}

fn platform(os: &str, arch: &str) -> Result<&'static str, DownloadError> {
    match (os, arch) {
        ("windows", "x86_64") => Ok("windows-x64.zip"),
        ("linux", "x86_64") => Ok("linux-x64.tar.gz"),
        ("macos", "aarch64") => Ok("macos-arm64.zip"),
        _ => Err(Unsupported),
    }
}

// Deserialize the signed bytes directly. A JSON Value silently retains
// only the last occurrence of a duplicate field.
#[derive(Deserialize)]
struct Manifest {
    version: String,
    files: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    name: String,
    size: u64,
    sha256: String,
    // Require a JSON object with named fields. Without flatten, serde
    // also accepts a positional array in place of a struct.
    #[serde(flatten)]
    _extra: std::collections::BTreeMap<String, serde::de::IgnoredAny>,
}

struct Package {
    url: String,
    github: bool,
    size: u64,
    digest: [u8; 32],
    comment: String,
}

fn source_uri(source: &str) -> Result<Uri, DownloadError> {
    // Even the loopback HTTP exception for update checks does not grant
    // permission to download executables.
    if super::allowed(source) != Ok(true) || source.contains(['#', '\\']) {
        return Err(Invalid);
    }
    source.parse().map_err(|_| Invalid)
}

fn package(
    source: &Uri,
    body: &[u8],
    current: &str,
    expected: &str,
    suffix: &str,
) -> Result<Package, DownloadError> {
    let Outcome::Newer { version, .. } = super::compare(body, current).map_err(|_| Invalid)? else {
        return Err(Invalid);
    };
    let manifest: Manifest = serde_json::from_slice(body).map_err(|_| Invalid)?;
    if version != expected
        || manifest
            .version
            .strip_prefix('v')
            .unwrap_or(&manifest.version)
            != version
    {
        return Err(Invalid);
    }
    // The only dynamic part of the name is the normalized semver value.
    let name = format!("shellpp-{version}-{suffix}");
    let mut matching = manifest
        .files
        .into_iter()
        .filter(|entry| entry.name == name);
    let entry = matching.next().ok_or(Invalid)?;
    if matching.next().is_some()
        || !(1..=MAX_PACKAGE_BYTES).contains(&entry.size)
        || entry.sha256.len() != 64
        || !entry.sha256.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(Invalid);
    }
    let mut digest = [0; 32];
    for (i, byte) in digest.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&entry.sha256[2 * i..2 * i + 2], 16).map_err(|_| Invalid)?;
    }

    // Only the two public GitHub URLs may follow HTTPS redirects to the
    // release CDN. A mirror may need a query token for sibling files. Keep
    // it on that exact authority, with redirects disabled and no URL logs.
    let release = format!("{GITHUB_DOWNLOAD}v{version}");
    let source_url = source.to_string();
    let github =
        source_url == DEFAULT_MANIFEST_URL || source_url == format!("{release}/latest.json");
    let url = if github {
        format!("{release}/{name}")
    } else {
        if source_url.starts_with(GITHUB_DOWNLOAD) {
            return Err(Invalid);
        }
        let authority = source.authority().ok_or(Invalid)?;
        let (directory, _) = source.path().rsplit_once('/').ok_or(Invalid)?;
        let mut url = format!("https://{authority}{directory}/{name}");
        if let Some(query) = source.query() {
            url.push('?');
            url.push_str(query);
        }
        url
    };
    Ok(Package {
        url,
        github,
        size: entry.size,
        digest,
        comment: format!("shellpp {version} {name}"),
    })
}

pub(super) fn download(
    source: &str,
    expected_version: &str,
    cancelled: &AtomicBool,
    progress: impl Fn(u64, u64),
) -> Result<Vec<u8>, DownloadError> {
    active(cancelled)?;
    let source = source.trim();
    let uri = source_uri(source)?;
    let suffix = platform(std::env::consts::OS, std::env::consts::ARCH)?;
    let current = super::current_version();
    let key = PublicKey::release();
    let manifest = super::verified_manifest(source, current, key.as_ref());
    active(cancelled)?;
    let body = manifest.map_err(|error| match error {
        CheckError::Unreachable | CheckError::NoRelease => Network,
        _ => Invalid,
    })?;
    let package = package(&uri, &body, current, expected_version, suffix)?;
    let get = |url: &str, timeout: Duration| {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(if package.github { 5 } else { 0 })
            .timeout_global(Some(timeout))
            .timeout_connect(Some(super::TIMEOUT))
            .timeout_recv_response(Some(super::TIMEOUT))
            .user_agent(format!("shellpp/{current}"))
            .build()
            .into();
        agent
            .get(url)
            .header("Accept-Encoding", "identity")
            .call()
            .map_err(|_| Network)
    };
    package.retrieve(&key.ok_or(Invalid)?, cancelled, progress, get)
}

impl Package {
    fn retrieve(
        &self,
        key: &PublicKey,
        cancelled: &AtomicBool,
        progress: impl Fn(u64, u64),
        get: impl Fn(&str, Duration) -> Result<Response<ureq::Body>, DownloadError>,
    ) -> Result<Vec<u8>, DownloadError> {
        let request = |url: &str, timeout| {
            active(cancelled)?;
            let response = get(url, timeout);
            active(cancelled)?;
            let response = response?;
            // A disabled or incomplete redirect, 206 or 204 is not a file.
            if response.status() != StatusCode::OK {
                return Err(Network);
            }
            Ok(response.into_body())
        };

        // Fetch the small detached signature first. Missing signatures
        // should not trigger a full archive download.
        let mut signature = Vec::new();
        let sig = request(&signature::signature_url(&self.url), super::TIMEOUT)?;
        let received = sig
            .into_reader()
            .take(signature::MAX_SIGNATURE_BYTES + 1)
            .read_to_end(&mut signature);
        active(cancelled)?;
        received.map_err(|_| Network)?;
        if signature.is_empty() || signature.len() as u64 > signature::MAX_SIGNATURE_BYTES {
            return Err(Invalid);
        }
        let signature = std::str::from_utf8(&signature).map_err(|_| Invalid)?;
        progress(0, self.size);
        let response = request(&self.url, PACKAGE_TIMEOUT)?;
        if response
            .content_length()
            .is_some_and(|len| len != self.size)
        {
            return Err(Invalid);
        }
        let mut reader = response.into_reader();
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(self.size as usize)
            .map_err(|_| Invalid)?;
        let mut hash = Sha256::new();
        let mut reported = 0;
        let mut chunk = [0; 32 * 1024];
        loop {
            active(cancelled)?;
            // Read at most one byte past the declared size without growing
            // the allocation, including for a chunked body with no length.
            let remaining = self.size as usize - bytes.len();
            let limit = chunk.len().min(remaining + 1);
            let result = reader.read(&mut chunk[..limit]);
            active(cancelled)?;
            let count = result.map_err(|_| Network)?;
            if count == 0 {
                break;
            }
            if count > remaining {
                return Err(Invalid);
            }
            hash.update(&chunk[..count]);
            bytes.extend_from_slice(&chunk[..count]);
            let received = bytes.len() as u64;
            if received < self.size && received - reported >= 64 * 1024 {
                progress(received, self.size);
                reported = received;
            }
        }

        let digest: [u8; 32] = hash.finalize().into();
        if bytes.len() as u64 != self.size || digest != self.digest {
            return Err(Invalid);
        }
        active(cancelled)?;
        let verified = key.verify(&bytes, signature);
        active(cancelled)?;
        if verified != Ok(self.comment.as_str()) {
            return Err(Invalid);
        }
        progress(self.size, self.size);
        active(cancelled)?;
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::fmt::Write as _;
    use std::io::Cursor;

    use serde_json::{Value, json};

    use super::*;
    use crate::updates::tests::Signer;

    const CURRENT: &str = "1.0.0-rc.6";
    const VERSION: &str = "1.0.0-rc.7";
    const SUFFIX: &str = "windows-x64.zip";
    const MIRROR: &str = "https://mirror.invalid:8443/path/latest.json?channel=test%2Frc";
    const PAYLOAD: &[u8] = b"example archive";

    fn entry(suffix: &str, data: &[u8]) -> Value {
        let mut digest = String::new();
        for byte in Sha256::digest(data) {
            write!(digest, "{byte:02x}").unwrap();
        }
        json!({
            "name": format!("shellpp-{VERSION}-{suffix}"),
            "size": data.len(),
            "sha256": digest,
        })
    }

    fn manifest(entry: Value) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "version": VERSION,
            "url": "https://unrelated.invalid/release-page",
            "files": [entry],
        }))
        .unwrap()
    }

    fn selected(data: &[u8]) -> Package {
        package(
            &source_uri(MIRROR).unwrap(),
            &manifest(entry(SUFFIX, data)),
            CURRENT,
            VERSION,
            SUFFIX,
        )
        .unwrap()
    }

    #[test]
    fn both_github_sources_pin_the_exact_archive_for_each_platform() {
        let release = format!("{GITHUB_DOWNLOAD}v{VERSION}");
        for (os, arch, suffix) in [
            ("windows", "x86_64", SUFFIX),
            ("linux", "x86_64", "linux-x64.tar.gz"),
            ("macos", "aarch64", "macos-arm64.zip"),
        ] {
            let body = serde_json::to_vec(&json!({
                "version": VERSION,
                "files": [entry("windows-x64-setup.exe", PAYLOAD), entry(suffix, PAYLOAD)]
            }))
            .unwrap();
            let target = platform(os, arch).unwrap();
            assert_eq!(target, suffix);
            for source in [
                DEFAULT_MANIFEST_URL.to_owned(),
                format!("{release}/latest.json"),
            ] {
                let package = package(
                    &source_uri(&source).unwrap(),
                    &body,
                    CURRENT,
                    VERSION,
                    target,
                )
                .unwrap();
                assert!(package.github);
                assert_eq!(package.url, format!("{release}/shellpp-{VERSION}-{suffix}"));
                assert_eq!(
                    package.comment,
                    format!("shellpp {VERSION} shellpp-{VERSION}-{suffix}")
                );
            }
        }
        assert_eq!(platform("macos", "x86_64"), Err(Unsupported));
        assert_eq!(platform("linux", "aarch64"), Err(Unsupported));
    }

    #[test]
    fn unsafe_sources_and_changed_or_ineligible_versions_are_rejected() {
        for source in [
            "http://127.0.0.1/latest.json",
            "http://mirror.invalid/latest.json",
            "https://user@mirror.invalid/latest.json",
            "https://mirror.invalid/latest.json#fragment",
            "file:///tmp/latest.json",
            "/latest.json",
        ] {
            assert_eq!(source_uri(source), Err(Invalid));
        }
        let source = source_uri(DEFAULT_MANIFEST_URL).unwrap();
        let body = manifest(entry(SUFFIX, PAYLOAD));
        for (current, expected) in [
            (CURRENT, "1.0.0-rc.8"),
            (CURRENT, "v1.0.0-rc.7"),
            (VERSION, VERSION),
            ("1.0.0", VERSION),
            ("0.9.9", VERSION),
        ] {
            assert!(matches!(
                package(&source, &body, current, expected, SUFFIX),
                Err(Invalid)
            ));
        }
        let wrong_tag = source_uri(&format!("{GITHUB_DOWNLOAD}v{CURRENT}/latest.json")).unwrap();
        assert!(matches!(
            package(&wrong_tag, &body, CURRENT, VERSION, SUFFIX),
            Err(Invalid)
        ));
        assert_eq!(
            download(
                "http://127.0.0.1/",
                VERSION,
                &AtomicBool::new(true),
                |_, _| unreachable!()
            ),
            Err(Cancelled)
        );
    }

    #[test]
    fn manifest_must_have_one_unambiguous_bounded_package() {
        let source = source_uri(MIRROR).unwrap();
        let invalid = |body: &[u8]| {
            assert!(matches!(
                package(&source, body, CURRENT, VERSION, SUFFIX),
                Err(Invalid)
            ))
        };
        let good = entry(SUFFIX, PAYLOAD);
        invalid(&manifest(entry("windows-x64-setup.exe", PAYLOAD)));
        invalid(format!(r#"{{"version":"{VERSION}","files":[{good},{good}]}}"#).as_bytes());
        invalid(format!(r#"{{"version":"{VERSION}","files":[],"files":[{good}]}}"#).as_bytes());
        invalid(
            format!(r#"{{"version":"{CURRENT}","version":"{VERSION}","files":[{good}]}}"#)
                .as_bytes(),
        );
        invalid(&manifest(good.clone())[..7]);
        invalid(&manifest(json!([
            good["name"],
            good["size"],
            good["sha256"]
        ])));
        let repeated = String::from_utf8(manifest(good.clone()))
            .unwrap()
            .replace(r#""size":"#, r#""size":1,"size":"#);
        invalid(repeated.as_bytes());
        for (field, value) in [
            ("name", json!(format!("../shellpp-{VERSION}-{SUFFIX}"))),
            ("size", json!(0)),
            ("size", json!(-1)),
            ("size", json!(1.5)),
            ("size", json!(MAX_PACKAGE_BYTES + 1)),
            ("size", json!("1")),
            ("sha256", json!("ff")),
            ("sha256", json!("zz".repeat(32))),
            ("sha256", json!("é".repeat(32))),
        ] {
            let mut item = good.clone();
            item[field] = value;
            invalid(&manifest(item));
        }
    }

    fn response(data: &[u8]) -> Response<ureq::Body> {
        // Use an unknown length as for a chunked HTTP response.
        Response::new(ureq::Body::builder().reader(Cursor::new(data.to_vec())))
    }

    #[test]
    fn mirror_uses_same_origin_sibling_urls_and_only_reports_completion_after_verification() {
        let signer = Signer::new();
        let package = selected(PAYLOAD);
        assert!(!package.github);
        let sig = signer.sign(PAYLOAD, &package.comment);
        let path = format!("https://mirror.invalid:8443/path/shellpp-{VERSION}-{SUFFIX}");
        let query = "?channel=test%2Frc";
        let requests = RefCell::new(Vec::new());
        let progress = RefCell::new(Vec::new());
        let result = package.retrieve(
            &signer.public(),
            &AtomicBool::new(false),
            |n, total| progress.borrow_mut().push((n, total)),
            |url, _| {
                requests.borrow_mut().push(url.to_owned());
                Ok(if url == package.url {
                    response(PAYLOAD)
                } else {
                    response(sig.as_bytes())
                })
            },
        );
        assert_eq!(result.unwrap(), PAYLOAD);
        assert_eq!(
            requests.into_inner(),
            [format!("{path}.minisig{query}"), format!("{path}{query}")]
        );
        assert_eq!(
            progress.into_inner(),
            [(0, package.size), (package.size, package.size)]
        );
    }

    #[test]
    fn both_digest_and_signature_including_the_package_comment_must_match() {
        let package = selected(PAYLOAD);
        let signer = Signer::new();
        let key = signer.public();
        let valid = signer.sign(PAYLOAD, &package.comment);
        let invalid = |data: &[u8], signature: &[u8]| {
            let result = package.retrieve(
                &key,
                &AtomicBool::new(false),
                |n, total| assert!(n < total),
                |url, _| Ok(response(if url == package.url { data } else { signature })),
            );
            assert_eq!(result, Err(Invalid));
        };
        invalid(&PAYLOAD[1..], valid.as_bytes());
        invalid(&[PAYLOAD, b"extra"].concat(), valid.as_bytes());
        let changed = vec![0; PAYLOAD.len()];
        invalid(&changed, signer.sign(&changed, &package.comment).as_bytes());
        for signature in [
            signer.sign(PAYLOAD, &format!("shellpp {VERSION} latest.json")),
            signer.sign(PAYLOAD, &package.comment.replace(VERSION, CURRENT)),
            signer.sign(
                PAYLOAD,
                &package.comment.replace(SUFFIX, "linux-x64.tar.gz"),
            ),
            Signer::new().sign(PAYLOAD, &package.comment),
            signer.sign(&changed, &package.comment),
            String::new(),
            "x".repeat(signature::MAX_SIGNATURE_BYTES as usize + 1),
        ] {
            invalid(PAYLOAD, signature.as_bytes());
        }
        invalid(PAYLOAD, &[0xff]);
    }

    #[test]
    fn refuses_bad_lengths_and_stops_before_the_archive_if_signature_request_fails() {
        let package = selected(PAYLOAD);
        let signer = Signer::new();
        let key = signer.public();
        let sig = signer.sign(PAYLOAD, &package.comment);
        let result = package.retrieve(
            &key,
            &AtomicBool::new(false),
            |_, _| unreachable!(),
            |url, _| {
                assert_eq!(url, signature::signature_url(&package.url));
                Err(Network)
            },
        );
        assert_eq!(result, Err(Network));
        let result = package.retrieve(
            &key,
            &AtomicBool::new(false),
            |_, _| {},
            |url, _| {
                Ok(if url == package.url {
                    Response::new(ureq::Body::builder().data(b"short".to_vec()))
                } else {
                    response(sig.as_bytes())
                })
            },
        );
        assert_eq!(result, Err(Invalid));
        let stop = AtomicBool::new(false);
        let result = package.retrieve(
            &key,
            &stop,
            |_, _| unreachable!(),
            |_, _| {
                stop.store(true, Ordering::Release);
                Err(Network)
            },
        );
        assert_eq!(result, Err(Cancelled));
    }

    #[test]
    fn rejects_non_200_and_honors_cancellation_before_and_during_reads() {
        let payload = vec![42; 256 * 1024];
        let package = selected(&payload);
        let signer = Signer::new();
        let sig = signer.sign(&payload, &package.comment);
        let key = signer.public();
        for status in [204u16, 206, 302, 404, 503] {
            let result = package.retrieve(
                &key,
                &AtomicBool::new(false),
                |_, _| {},
                |url, _| {
                    if url != package.url {
                        return Ok(response(sig.as_bytes()));
                    }
                    Ok(Response::builder()
                        .status(status)
                        .body(ureq::Body::builder().data(payload.clone()))
                        .unwrap())
                },
            );
            assert_eq!(result, Err(Network));
        }
        for cancel_at in [0, 64 * 1024] {
            let started = Cell::new(false);
            let stop = AtomicBool::new(false);
            let result = package.retrieve(
                &key,
                &stop,
                |n, _| {
                    if n >= cancel_at {
                        stop.store(true, Ordering::Release);
                    }
                },
                |url, _| {
                    if url != package.url {
                        return Ok(response(sig.as_bytes()));
                    }
                    started.set(true);
                    Ok(response(&payload))
                },
            );
            assert_eq!(result, Err(Cancelled));
            assert_eq!(started.get(), cancel_at > 0);
        }
    }
}
