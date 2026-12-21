use std::io::Read;
use std::time::Duration;

use reqwest::Url;
use reqwest::blocking::Client;
use reqwest::header::ACCEPT;
use reqwest::redirect::Policy;
use serde_json::Value;
use sha2::{Digest, Sha256};

const REPO_OWNER: &str = "TheHadesc";
const REPO_NAME: &str = "dsdpi";
const LATEST_RELEASE_URL: &str = "https://api.github.com/repos/TheHadesc/dsdpi/releases/latest";
const USER_AGENT: &str = concat!("dsdpi/", env!("CARGO_PKG_VERSION"));
const GITHUB_API_VERSION: &str = "2022-11-28";

const ALLOWED_HOSTS: &[&str] = &[
    "github.com",
    "release-assets.githubusercontent.com",
    "objects.githubusercontent.com",
    "api.github.com",
];

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const API_TIMEOUT: Duration = Duration::from_secs(20);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(180);

const MAX_REDIRECTS: usize = 5;
const MAX_API_RESPONSE_BYTES: u64 = 1024 * 1024;
const MAX_DOWNLOAD_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    download_url: String,
    size: u64,
    sha256: [u8; 32],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Version {
    major: u64,
    minor: u64,
    patch: u64,
}

pub fn check(current: &str) -> Result<Option<Release>, String> {
    parse_current_version(current)?;

    let api_url =
        Url::parse(LATEST_RELEASE_URL).map_err(|err| format!("invalid GitHub API URL: {err}"))?;
    validate_allowed_url(&api_url)?;

    let client = build_client(API_TIMEOUT)?;
    let response = client
        .get(api_url)
        .header(ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", GITHUB_API_VERSION)
        .send()
        .map_err(|err| format!("Güncelleme kontrol edilemedi: {}", err.without_url()))?;

    if response.url().as_str() != LATEST_RELEASE_URL {
        return Err("GitHub sürüm adresi değişti.".to_owned());
    }

    if !response.status().is_success() {
        return Err(format!(
            "GitHub API returned unexpected HTTP status {}",
            response.status()
        ));
    }

    if let Some(len) = response.content_length() {
        if len > MAX_API_RESPONSE_BYTES {
            return Err(format!(
                "GitHub release response too large ({len} bytes > {MAX_API_RESPONSE_BYTES})"
            ));
        }
    }

    let initial_cap = response
        .content_length()
        .and_then(|len| usize::try_from(len).ok())
        .unwrap_or(0)
        .min(64 * 1024);
    let body = read_bounded(response, MAX_API_RESPONSE_BYTES, initial_cap)?;
    parse_release_metadata(&body, current)
}

pub fn download(release: &Release) -> Result<Vec<u8>, String> {
    if release.size == 0 || release.size > MAX_DOWNLOAD_BYTES {
        return Err(format!(
            "release asset size {} out of allowed bounds (1..={MAX_DOWNLOAD_BYTES})",
            release.size
        ));
    }

    let tag = format!("v{}", release.version);
    parse_release_tag(&tag)?;
    let asset_name = expected_asset_name(&release.version);
    let expected_url = expected_download_url(&tag, &asset_name);
    validate_exact_github_url(&release.download_url, &expected_url, "release download URL")?;

    let download_url =
        Url::parse(&release.download_url).map_err(|err| format!("invalid download URL: {err}"))?;
    validate_allowed_url(&download_url)?;

    let client = build_client(DOWNLOAD_TIMEOUT)?;
    let response = client
        .get(download_url)
        .header(ACCEPT, "application/octet-stream")
        .send()
        .map_err(|err| format!("Güncelleme indirilemedi: {}", err.without_url()))?;

    validate_allowed_url(response.url())?;

    if !response.status().is_success() {
        return Err(format!(
            "release download returned unexpected HTTP status {}",
            response.status()
        ));
    }

    if let Some(len) = response.content_length() {
        if len > MAX_DOWNLOAD_BYTES {
            return Err(format!(
                "release download content length {len} exceeds maximum {MAX_DOWNLOAD_BYTES}"
            ));
        }
        if len != release.size {
            return Err(format!(
                "release download content length mismatch: expected {}, got {len}",
                release.size
            ));
        }
    }

    let initial_cap = usize::try_from(release.size).unwrap_or(0);
    let bytes = read_bounded(response, release.size, initial_cap)?;
    verify_download_bytes(&bytes, release.size, &release.sha256)?;
    Ok(bytes)
}

fn build_client(timeout: Duration) -> Result<Client, String> {
    let policy = Policy::custom(|attempt| {
        if attempt.previous().len() >= MAX_REDIRECTS {
            return attempt.error("too many redirects");
        }
        match validate_allowed_url(attempt.url()) {
            Ok(()) => attempt.follow(),
            Err(err) => attempt.error(err),
        }
    });

    Client::builder()
        .https_only(true)
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(timeout)
        .user_agent(USER_AGENT)
        .redirect(policy)
        .build()
        .map_err(|err| format!("failed to build HTTP client: {err}"))
}

fn read_bounded<R: Read>(
    reader: R,
    max_bytes: u64,
    initial_capacity: usize,
) -> Result<Vec<u8>, String> {
    let mut buf = Vec::with_capacity(initial_capacity);
    let mut limited = reader.take(max_bytes.saturating_add(1));
    limited
        .read_to_end(&mut buf)
        .map_err(|err| format!("failed to read HTTP response body: {err}"))?;
    if buf.len() as u64 > max_bytes {
        return Err(format!(
            "HTTP response body exceeded limit of {max_bytes} bytes"
        ));
    }
    Ok(buf)
}

fn parse_release_metadata(body: &[u8], current: &str) -> Result<Option<Release>, String> {
    let current_version = parse_current_version(current)?;

    let value: Value = serde_json::from_slice(body)
        .map_err(|err| format!("failed to parse GitHub release JSON: {err}"))?;
    let obj = value
        .as_object()
        .ok_or_else(|| "GitHub release payload must be a JSON object".to_string())?;

    match obj.get("draft").and_then(Value::as_bool) {
        Some(false) => {}
        Some(true) => return Err("draft release rejected".to_string()),
        None => return Err("release metadata missing boolean 'draft' field".to_string()),
    }

    match obj.get("prerelease").and_then(Value::as_bool) {
        Some(false) => {}
        Some(true) => return Err("prerelease rejected".to_string()),
        None => return Err("release metadata missing boolean 'prerelease' field".to_string()),
    }

    let tag_name = obj
        .get("tag_name")
        .and_then(Value::as_str)
        .ok_or_else(|| "release metadata missing string 'tag_name' field".to_string())?;
    let (release_version, version_string) = parse_release_tag(tag_name)?;

    let html_url = obj
        .get("html_url")
        .and_then(Value::as_str)
        .ok_or_else(|| "release metadata missing string 'html_url' field".to_string())?;
    validate_exact_github_url(html_url, &expected_tag_url(tag_name), "release html_url")?;

    if release_version <= current_version {
        return Ok(None);
    }

    let assets = obj
        .get("assets")
        .and_then(Value::as_array)
        .ok_or_else(|| "release metadata missing 'assets' array".to_string())?;

    let asset_name = expected_asset_name(&version_string);
    let mut matched_asset = None;
    for asset in assets {
        let Some(asset_obj) = asset.as_object() else {
            continue;
        };
        if asset_obj.get("name").and_then(Value::as_str) == Some(asset_name.as_str()) {
            if matched_asset.is_some() {
                return Err(format!("duplicate release asset '{asset_name}'"));
            }
            matched_asset = Some(asset_obj);
        }
    }

    let asset =
        matched_asset.ok_or_else(|| format!("release missing expected asset '{asset_name}'"))?;

    if asset.get("state").and_then(Value::as_str) != Some("uploaded") {
        return Err("Kurulum dosyası henüz yayımlanmamış.".to_owned());
    }

    let size = asset
        .get("size")
        .and_then(Value::as_u64)
        .ok_or_else(|| "release asset missing integer 'size' field".to_string())?;
    if size == 0 || size > MAX_DOWNLOAD_BYTES {
        return Err(format!(
            "release asset size {size} out of allowed bounds (1..={MAX_DOWNLOAD_BYTES})"
        ));
    }

    let digest_str = asset
        .get("digest")
        .and_then(Value::as_str)
        .ok_or_else(|| "release asset missing required 'digest' field".to_string())?;
    let sha256 = parse_sha256_digest(digest_str)?;

    let download_url = asset
        .get("browser_download_url")
        .and_then(Value::as_str)
        .ok_or_else(|| "release asset missing 'browser_download_url' field".to_string())?;
    let expected_url = expected_download_url(tag_name, &asset_name);
    validate_exact_github_url(download_url, &expected_url, "asset browser_download_url")?;

    Ok(Some(Release {
        version: version_string,
        download_url: download_url.to_string(),
        size,
        sha256,
    }))
}

fn parse_numeric_part(part: Option<&str>) -> Result<u64, String> {
    let part = part.ok_or_else(|| "missing version component".to_string())?;
    if part.is_empty()
        || (part.len() > 1 && part.starts_with('0'))
        || !part.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(format!("invalid numeric version component '{part}'"));
    }
    part.parse::<u64>()
        .map_err(|_| format!("version component out of range '{part}'"))
}

fn parse_semver_core(input: &str) -> Result<Version, String> {
    let mut parts = input.split('.');
    let major = parse_numeric_part(parts.next())?;
    let minor = parse_numeric_part(parts.next())?;
    let patch = parse_numeric_part(parts.next())?;
    if parts.next().is_some() {
        return Err(format!(
            "invalid version '{input}': expected MAJOR.MINOR.PATCH"
        ));
    }
    Ok(Version {
        major,
        minor,
        patch,
    })
}

fn parse_release_tag(tag: &str) -> Result<(Version, String), String> {
    let Some(core) = tag.strip_prefix('v') else {
        return Err(format!(
            "release tag '{tag}' must start with 'v' and match vMAJOR.MINOR.PATCH"
        ));
    };
    let version = parse_semver_core(core)?;
    Ok((version, core.to_string()))
}

fn parse_current_version(current: &str) -> Result<Version, String> {
    let core = current.strip_prefix('v').unwrap_or(current);
    parse_semver_core(core).map_err(|err| format!("invalid current version '{current}': {err}"))
}

fn expected_tag_url(tag: &str) -> String {
    format!("https://github.com/{REPO_OWNER}/{REPO_NAME}/releases/tag/{tag}")
}

fn expected_asset_name(version: &str) -> String {
    format!("dsdpi-{version}-windows-x64-setup.exe")
}

fn expected_download_url(tag: &str, asset_name: &str) -> String {
    format!("https://github.com/{REPO_OWNER}/{REPO_NAME}/releases/download/{tag}/{asset_name}")
}

fn validate_allowed_url(url: &Url) -> Result<(), String> {
    if url.scheme() != "https" {
        return Err(format!("non-HTTPS URL rejected: {}", url.scheme()));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("URL containing credentials rejected".to_string());
    }
    if url.port().is_some() {
        return Err("URL with non-standard port rejected".to_string());
    }
    let Some(host) = url.host_str() else {
        return Err("URL missing host".to_string());
    };
    if !ALLOWED_HOSTS
        .iter()
        .any(|allowed| host.eq_ignore_ascii_case(allowed))
    {
        return Err(format!("disallowed host '{host}'"));
    }
    Ok(())
}

fn validate_exact_github_url(actual: &str, expected: &str, label: &str) -> Result<(), String> {
    if actual != expected {
        return Err(format!(
            "{label} does not match expected GitHub release URL"
        ));
    }
    let parsed = Url::parse(actual).map_err(|err| format!("invalid {label}: {err}"))?;
    if parsed.scheme() != "https"
        || parsed.host_str() != Some("github.com")
        || parsed.port().is_some()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || parsed.as_str() != expected
    {
        return Err(format!("{label} failed strict GitHub URL validation"));
    }
    Ok(())
}

fn decode_hex_nibble(byte: u8) -> Result<u8, String> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err("asset sha256 digest contains non-hex characters".to_string()),
    }
}

fn parse_sha256_digest(digest: &str) -> Result<[u8; 32], String> {
    let Some(hex) = digest.strip_prefix("sha256:") else {
        return Err("asset digest must start with 'sha256:'".to_string());
    };
    if hex.len() != 64 {
        return Err(format!(
            "asset sha256 digest must be 64 hex characters, got {}",
            hex.len()
        ));
    }
    let mut out = [0u8; 32];
    let bytes = hex.as_bytes();
    for (i, slot) in out.iter_mut().enumerate() {
        let hi = decode_hex_nibble(bytes[i * 2])?;
        let lo = decode_hex_nibble(bytes[i * 2 + 1])?;
        *slot = (hi << 4) | lo;
    }
    Ok(out)
}

fn verify_download_bytes(
    bytes: &[u8],
    expected_size: u64,
    expected_sha256: &[u8; 32],
) -> Result<(), String> {
    if expected_size == 0 || expected_size > MAX_DOWNLOAD_BYTES {
        return Err(format!("invalid expected download size {expected_size}"));
    }
    let actual_size = bytes.len() as u64;
    if actual_size != expected_size {
        return Err(format!(
            "downloaded size mismatch: expected {expected_size} bytes, got {actual_size} bytes"
        ));
    }
    let actual_digest = Sha256::digest(bytes);
    let mut diff = 0u8;
    for (a, b) in actual_digest.as_slice().iter().zip(expected_sha256.iter()) {
        diff |= a ^ b;
    }
    if diff != 0 {
        return Err("downloaded installer SHA-256 verification failed".to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write;

    const SAMPLE_DIGEST_HEX: &str =
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

    fn sha256_hex(bytes: &[u8]) -> String {
        let digest = Sha256::digest(bytes);
        let mut out = String::with_capacity(64);
        for byte in digest.as_slice() {
            let _ = write!(&mut out, "{byte:02x}");
        }
        out
    }

    fn release_fixture(tag: &str, version: &str) -> Value {
        let asset_name = format!("dsdpi-{version}-windows-x64-setup.exe");
        serde_json::json!({
            "tag_name": tag,
            "html_url": format!("https://github.com/TheHadesc/dsdpi/releases/tag/{tag}"),
            "draft": false,
            "prerelease": false,
            "assets": [
                {
                    "name": "SHA256SUMS.txt",
                    "size": 128,
                    "digest": format!("sha256:{SAMPLE_DIGEST_HEX}"),
                    "browser_download_url": format!(
                        "https://github.com/TheHadesc/dsdpi/releases/download/{tag}/SHA256SUMS.txt"
                    )
                },
                {
                    "name": asset_name,
                    "state": "uploaded",
                    "size": 4096,
                    "digest": format!("sha256:{SAMPLE_DIGEST_HEX}"),
                    "browser_download_url": format!(
                        "https://github.com/TheHadesc/dsdpi/releases/download/{tag}/dsdpi-{version}-windows-x64-setup.exe"
                    )
                }
            ]
        })
    }

    fn parse_fixture(value: &Value, current: &str) -> Result<Option<Release>, String> {
        let bytes = serde_json::to_vec(value).expect("serialize fixture");
        parse_release_metadata(&bytes, current)
    }

    #[test]
    fn parses_valid_newer_release() {
        let fixture = release_fixture("v0.3.2", "0.3.2");
        let release = parse_fixture(&fixture, "0.3.1")
            .expect("valid release should parse")
            .expect("newer release should be returned");
        assert_eq!(release.version, "0.3.2");
        assert_eq!(release.size, 4096);
        assert_eq!(
            release.download_url,
            "https://github.com/TheHadesc/dsdpi/releases/download/v0.3.2/dsdpi-0.3.2-windows-x64-setup.exe"
        );
        assert_eq!(
            release.sha256,
            parse_sha256_digest(&format!("sha256:{SAMPLE_DIGEST_HEX}")).unwrap()
        );

        let with_v_current = parse_fixture(&fixture, "v0.3.1")
            .expect("v-prefixed current version should be accepted")
            .expect("newer release should be returned");
        assert_eq!(with_v_current.version, "0.3.2");
    }

    #[test]
    fn compares_versions_numerically() {
        let same = release_fixture("v0.3.1", "0.3.1");
        assert!(parse_fixture(&same, "0.3.1").unwrap().is_none());

        let older = release_fixture("v0.2.9", "0.2.9");
        assert!(parse_fixture(&older, "0.3.1").unwrap().is_none());

        let newer_multi_digit = release_fixture("v0.3.10", "0.3.10");
        let release = parse_fixture(&newer_multi_digit, "0.3.2")
            .unwrap()
            .expect("0.3.10 must be newer than 0.3.2");
        assert_eq!(release.version, "0.3.10");
    }

    #[test]
    fn rejects_draft_and_prerelease() {
        let mut draft = release_fixture("v0.3.2", "0.3.2");
        draft["draft"] = Value::Bool(true);
        assert!(parse_fixture(&draft, "0.3.1").is_err());

        let mut prerelease = release_fixture("v0.3.2", "0.3.2");
        prerelease["prerelease"] = Value::Bool(true);
        assert!(parse_fixture(&prerelease, "0.3.1").is_err());

        let mut missing_flags = release_fixture("v0.3.2", "0.3.2");
        missing_flags.as_object_mut().unwrap().remove("draft");
        assert!(parse_fixture(&missing_flags, "0.3.1").is_err());
    }

    #[test]
    fn rejects_invalid_versions() {
        for bad_tag in [
            "0.3.2",
            "V0.3.2",
            "v0.3.2-rc.1",
            "v0.3.2+build.1",
            "v0.03.2",
            "v0.3",
            "v0.3.2.1",
            "v0.3.2 ",
        ] {
            let mut fixture = release_fixture("v0.3.2", "0.3.2");
            fixture["tag_name"] = Value::String(bad_tag.to_string());
            fixture["html_url"] = Value::String(format!(
                "https://github.com/TheHadesc/dsdpi/releases/tag/{bad_tag}"
            ));
            assert!(
                parse_fixture(&fixture, "0.3.1").is_err(),
                "expected tag '{bad_tag}' to be rejected"
            );
        }

        let valid = release_fixture("v0.3.2", "0.3.2");
        assert!(parse_fixture(&valid, "0.3.1-beta.1").is_err());
        assert!(parse_fixture(&valid, "0.3").is_err());
    }

    #[test]
    fn rejects_missing_wrong_duplicate_or_out_of_bounds_asset() {
        let mut wrong_name = release_fixture("v0.3.2", "0.3.2");
        wrong_name["assets"][1]["name"] = Value::String("dsdpi-0.3.2-windows-x86-setup.exe".into());
        assert!(parse_fixture(&wrong_name, "0.3.1").is_err());

        let mut duplicate = release_fixture("v0.3.2", "0.3.2");
        let cloned = duplicate["assets"][1].clone();
        duplicate["assets"].as_array_mut().unwrap().push(cloned);
        assert!(parse_fixture(&duplicate, "0.3.1").is_err());

        let mut zero_size = release_fixture("v0.3.2", "0.3.2");
        zero_size["assets"][1]["size"] = Value::from(0u64);
        assert!(parse_fixture(&zero_size, "0.3.1").is_err());

        let mut oversized = release_fixture("v0.3.2", "0.3.2");
        oversized["assets"][1]["size"] = Value::from(MAX_DOWNLOAD_BYTES + 1);
        assert!(parse_fixture(&oversized, "0.3.1").is_err());
    }

    #[test]
    fn rejects_missing_or_invalid_digest() {
        let mut missing = release_fixture("v0.3.2", "0.3.2");
        missing["assets"][1]
            .as_object_mut()
            .unwrap()
            .remove("digest");
        assert!(parse_fixture(&missing, "0.3.1").is_err());

        for bad_digest in [
            SAMPLE_DIGEST_HEX,
            "sha512:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            "sha256:abcd",
            "sha256:zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz",
        ] {
            let mut fixture = release_fixture("v0.3.2", "0.3.2");
            fixture["assets"][1]["digest"] = Value::String(bad_digest.to_string());
            assert!(
                parse_fixture(&fixture, "0.3.1").is_err(),
                "expected digest '{bad_digest}' to be rejected"
            );
        }
    }

    #[test]
    fn rejects_invalid_github_urls() {
        let mut wrong_repo_html = release_fixture("v0.3.2", "0.3.2");
        wrong_repo_html["html_url"] =
            Value::String("https://github.com/OtherOwner/dsdpi/releases/tag/v0.3.2".into());
        assert!(parse_fixture(&wrong_repo_html, "0.3.1").is_err());

        let mut wrong_tag_download = release_fixture("v0.3.2", "0.3.2");
        wrong_tag_download["assets"][1]["browser_download_url"] = Value::String(
            "https://github.com/TheHadesc/dsdpi/releases/download/v0.3.1/dsdpi-0.3.2-windows-x64-setup.exe"
                .into(),
        );
        assert!(parse_fixture(&wrong_tag_download, "0.3.1").is_err());

        let mut http_download = release_fixture("v0.3.2", "0.3.2");
        http_download["assets"][1]["browser_download_url"] = Value::String(
            "http://github.com/TheHadesc/dsdpi/releases/download/v0.3.2/dsdpi-0.3.2-windows-x64-setup.exe"
                .into(),
        );
        assert!(parse_fixture(&http_download, "0.3.1").is_err());

        let mut query_download = release_fixture("v0.3.2", "0.3.2");
        query_download["assets"][1]["browser_download_url"] = Value::String(
            "https://github.com/TheHadesc/dsdpi/releases/download/v0.3.2/dsdpi-0.3.2-windows-x64-setup.exe?raw=1"
                .into(),
        );
        assert!(parse_fixture(&query_download, "0.3.1").is_err());
    }

    #[test]
    fn validates_allowed_hosts_and_https_only() {
        for allowed in [
            "https://api.github.com/repos/TheHadesc/dsdpi/releases/latest",
            "https://github.com/TheHadesc/dsdpi/releases/download/v0.3.2/dsdpi-0.3.2-windows-x64-setup.exe",
            "https://release-assets.githubusercontent.com/github-production-release-asset/file",
            "https://objects.githubusercontent.com/github-production-release-asset/file",
        ] {
            let url = Url::parse(allowed).unwrap();
            assert!(
                validate_allowed_url(&url).is_ok(),
                "expected '{allowed}' to be allowed"
            );
        }

        for rejected in [
            "http://github.com/TheHadesc/dsdpi",
            "https://evil.example/dsdpi.exe",
            "https://github.com.evil.example/dsdpi.exe",
            "https://github.com:8443/TheHadesc/dsdpi",
            "https://user@github.com/TheHadesc/dsdpi",
        ] {
            let url = Url::parse(rejected).unwrap();
            assert!(
                validate_allowed_url(&url).is_err(),
                "expected '{rejected}' to be rejected"
            );
        }
    }

    #[test]
    fn verifies_download_bytes_and_bounded_reads() {
        let payload = b"dsdpi-installer-fixture-bytes";
        let expected_sha256 =
            parse_sha256_digest(&format!("sha256:{}", sha256_hex(payload))).expect("valid digest");
        let expected_size = payload.len() as u64;

        assert!(verify_download_bytes(payload, expected_size, &expected_sha256).is_ok());

        let mut corrupted = payload.to_vec();
        corrupted[0] ^= 0xff;
        assert!(verify_download_bytes(&corrupted, expected_size, &expected_sha256).is_err());

        assert!(verify_download_bytes(payload, expected_size + 1, &expected_sha256).is_err());
        assert!(
            verify_download_bytes(
                &payload[..payload.len() - 1],
                expected_size,
                &expected_sha256
            )
            .is_err()
        );

        let exact =
            read_bounded(&payload[..], expected_size, 0).expect("exact limit should succeed");
        assert_eq!(exact, payload);
        assert!(read_bounded(&payload[..], expected_size - 1, 0).is_err());
    }

    #[test]
    #[ignore = "requires Internet access; downloads but never runs the installer"]
    fn verifies_published_release_download() {
        let release = check("0.0.0")
            .expect("GitHub release check")
            .expect("published release");
        let bytes = download(&release).expect("verified installer download");
        assert_eq!(bytes.len() as u64, release.size);
    }
}
