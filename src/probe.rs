use std::io::{ErrorKind, Read};
use std::net::IpAddr;
use std::time::Duration;

use reqwest::blocking::Client;
use reqwest::redirect::Policy;
use reqwest::{StatusCode, Url};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(6);
const USER_AGENT: &str = concat!("dsdpi/", env!("CARGO_PKG_VERSION"));

pub fn target(input: &str) -> Result<Url, String> {
    let raw = input.trim();
    if raw.is_empty() {
        return Err("Geçerli bir HTTPS adresi veya alan adı girin.".to_owned());
    }
    if raw.chars().any(|ch| ch.is_control() || ch.is_whitespace()) {
        return Err("Adres boşluk veya kontrol karakteri içeremez.".to_owned());
    }

    let url = if raw
        .split_once("://")
        .is_some_and(|(scheme, _)| !scheme.contains(['/', '?', '#']))
    {
        Url::parse(raw).map_err(|_| "Geçerli bir HTTPS adresi girin.".to_owned())?
    } else {
        if raw.starts_with('/') || raw.starts_with('\\') {
            return Err("Yalnızca alan adı veya https:// adresi kullanılabilir.".to_owned());
        }
        Url::parse(&format!("https://{raw}"))
            .map_err(|_| "Geçerli bir HTTPS adresi veya alan adı girin.".to_owned())?
    };

    validate_url(&url)?;
    Ok(url)
}

pub fn reachable(url: &Url) -> Result<bool, String> {
    validate_url(url)?;

    let client = build_client()?;
    let mut response = match client.get(url.clone()).send() {
        Ok(response) => response,
        Err(_) => return Ok(false),
    };

    if !is_reachable_status(response.status()) {
        return Ok(false);
    }

    Ok(verify_first_body_byte(&mut response))
}

fn build_client() -> Result<Client, String> {
    Client::builder()
        .https_only(true)
        .http1_only()
        .no_proxy()
        .redirect(Policy::none())
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .pool_max_idle_per_host(0)
        .user_agent(USER_AGENT)
        .build()
        .map_err(|err| format!("HTTPS istemcisi oluşturulamadı: {err}"))
}

fn validate_url(url: &Url) -> Result<(), String> {
    if url.scheme() != "https" || url.cannot_be_a_base() {
        return Err("Yalnızca HTTPS adresleri desteklenir.".to_owned());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Kimlik bilgisi içeren adresler desteklenmez.".to_owned());
    }
    if url.port().is_some() {
        return Err("Standart dışı port içeren adresler desteklenmez.".to_owned());
    }

    let Some(host) = url.host_str() else {
        return Err("Geçerli bir alan adı gerekli.".to_owned());
    };
    if host.starts_with('[') || host.ends_with(']') {
        return Err("IP adresleri desteklenmez; alan adı girin.".to_owned());
    }
    if host.ends_with("..") {
        return Err("Geçerli bir alan adı gerekli.".to_owned());
    }

    let normalized = host.strip_suffix('.').unwrap_or(host);
    if normalized.is_empty() {
        return Err("Geçerli bir alan adı gerekli.".to_owned());
    }
    if normalized.parse::<IpAddr>().is_ok() {
        return Err("IP adresleri desteklenmez; alan adı girin.".to_owned());
    }
    if is_localhost(normalized) {
        return Err("localhost adresleri desteklenmez.".to_owned());
    }
    if !is_valid_domain(normalized) {
        return Err("Geçerli bir alan adı girin.".to_owned());
    }

    Ok(())
}

fn is_localhost(host: &str) -> bool {
    let lower = host.to_ascii_lowercase();
    lower == "localhost" || lower.ends_with(".localhost")
}

pub(crate) fn is_valid_domain(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    let mut count = 0usize;
    let mut last = "";
    for label in host.split('.') {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return false;
        }
        last = label;
        count += 1;
    }
    count >= 2 && !last.bytes().all(|byte| byte.is_ascii_digit())
}

fn is_reachable_status(status: StatusCode) -> bool {
    status.is_success() || status.is_redirection()
}

fn verify_first_body_byte<R: Read>(reader: &mut R) -> bool {
    let mut byte = [0u8; 1];
    loop {
        match reader.read(&mut byte) {
            Ok(_) => return true,
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{self, Cursor};

    struct FailReader {
        interrupts_left: usize,
        kind: ErrorKind,
    }

    impl Read for FailReader {
        fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
            if self.interrupts_left > 0 {
                self.interrupts_left -= 1;
                return Err(io::Error::new(ErrorKind::Interrupted, "interrupted"));
            }
            Err(io::Error::new(self.kind, "read failed"))
        }
    }

    struct InterruptedThenData {
        interrupted: bool,
        data: u8,
    }

    impl Read for InterruptedThenData {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if !self.interrupted {
                self.interrupted = true;
                return Err(io::Error::new(ErrorKind::Interrupted, "interrupted"));
            }
            buf[0] = self.data;
            Ok(1)
        }
    }

    #[test]
    fn accepts_valid_domains_and_https_urls() {
        let bare = target("  example.com  ").expect("bare domain should be accepted");
        assert_eq!(bare.as_str(), "https://example.com/");

        let with_path = target("sub.example.com/status?check=1").expect("domain with path");
        assert_eq!(with_path.as_str(), "https://sub.example.com/status?check=1");

        let explicit_https =
            target("HTTPS://Example.COM/path").expect("uppercase HTTPS scheme should normalize");
        assert_eq!(explicit_https.as_str(), "https://example.com/path");

        let standard_port =
            target("https://example.com:443/test").expect("explicit standard 443 port");
        assert_eq!(standard_port.as_str(), "https://example.com/test");
        assert_eq!(standard_port.port(), None);

        let fqdn = target("https://example.com./").expect("FQDN trailing dot");
        assert_eq!(fqdn.host_str(), Some("example.com."));
    }

    #[test]
    fn nested_url_does_not_override_the_probe_target() {
        let url = target("example.com/login?next=https://other.org").unwrap();
        assert_eq!(
            url.as_str(),
            "https://example.com/login?next=https://other.org"
        );
        assert!(target("http://example.com/?next=https://other.org").is_err());
    }

    #[test]
    fn rejects_empty_whitespace_and_non_https_schemes() {
        for rejected in [
            "",
            "   ",
            "https://exa mple.com",
            "https://exa\nmple.com",
            "http://example.com",
            "ftp://example.com",
            "file:///etc/hosts",
            "javascript:alert(1)",
            "http:example.com",
            "https:example.com",
            "http:443",
            "//example.com",
            "/example.com",
            "\\example.com",
        ] {
            assert!(
                target(rejected).is_err(),
                "expected '{rejected}' to be rejected"
            );
        }
    }

    #[test]
    fn rejects_credentials_and_non_standard_ports() {
        for rejected in [
            "https://user@example.com",
            "https://user:pass@example.com",
            "user:pass@example.com",
            "mailto:user@example.com",
            "https://example.com:8443",
            "https://example.com:80",
            "example.com:8443",
            "example.com:8080/path",
        ] {
            assert!(
                target(rejected).is_err(),
                "expected '{rejected}' to be rejected"
            );
        }
    }

    #[test]
    fn rejects_ip_literals_localhost_and_invalid_domains() {
        for rejected in [
            "127.0.0.1",
            "https://127.0.0.1",
            "https://8.8.8.8",
            "https://2130706433",
            "https://0x7f.0.0.1",
            "[::1]",
            "https://[::1]",
            "https://[2001:db8::1]",
            "localhost",
            "https://localhost",
            "https://localhost.",
            "https://LOCALHOST/test",
            "sub.localhost",
            "https://sub.localhost.",
            "intranet",
            ".example.com",
            "example..com",
            "example.com..",
            "-example.com",
            "example-.com",
            "example.123",
        ] {
            assert!(
                target(rejected).is_err(),
                "expected '{rejected}' to be rejected"
            );
        }
    }

    #[test]
    fn reachable_rejects_invalid_url_before_network() {
        for invalid in [
            "http://example.com",
            "https://127.0.0.1",
            "https://localhost",
            "https://example.com:8443",
            "https://user@example.com",
        ] {
            let url = Url::parse(invalid).expect("fixture parses as generic URL");
            assert!(
                reachable(&url).is_err(),
                "expected reachable('{invalid}') to return Err"
            );
        }
    }

    #[test]
    fn classifies_http_status_codes() {
        assert!(is_reachable_status(StatusCode::OK));
        assert!(is_reachable_status(StatusCode::NO_CONTENT));
        assert!(is_reachable_status(StatusCode::MOVED_PERMANENTLY));
        assert!(is_reachable_status(StatusCode::FOUND));
        assert!(is_reachable_status(StatusCode::TEMPORARY_REDIRECT));

        assert!(!is_reachable_status(StatusCode::CONTINUE));
        assert!(!is_reachable_status(StatusCode::BAD_REQUEST));
        assert!(!is_reachable_status(StatusCode::FORBIDDEN));
        assert!(!is_reachable_status(StatusCode::NOT_FOUND));
        assert!(!is_reachable_status(StatusCode::INTERNAL_SERVER_ERROR));
        assert!(!is_reachable_status(StatusCode::SERVICE_UNAVAILABLE));
    }

    #[test]
    fn verifies_first_body_byte_or_clean_eof() {
        let mut non_empty = Cursor::new(b"<html>".as_slice());
        assert!(verify_first_body_byte(&mut non_empty));
        assert_eq!(non_empty.position(), 1);

        let mut empty = Cursor::new(b"".as_slice());
        assert!(verify_first_body_byte(&mut empty));

        let mut retried = InterruptedThenData {
            interrupted: false,
            data: b'x',
        };
        assert!(verify_first_body_byte(&mut retried));

        let mut timed_out = FailReader {
            interrupts_left: 1,
            kind: ErrorKind::TimedOut,
        };
        assert!(!verify_first_body_byte(&mut timed_out));

        let mut reset = FailReader {
            interrupts_left: 0,
            kind: ErrorKind::ConnectionReset,
        };
        assert!(!verify_first_body_byte(&mut reset));
    }

    #[test]
    fn builds_probe_client_without_network() {
        assert!(build_client().is_ok());
    }
}
