use std::collections::BTreeSet;
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use reqwest::blocking::Client;
use reqwest::header::ACCEPT;
use reqwest::redirect::Policy;
use reqwest::{StatusCode, Url};
use serde_json::Value;

use crate::probe;

const DOH_HOST: &str = "cloudflare-dns.com";
const DOH_ENDPOINT: &str = "https://cloudflare-dns.com/dns-query";
const DOH_BOOTSTRAP_ADDRS: [SocketAddr; 4] = [
    SocketAddr::new(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)), 443),
    SocketAddr::new(IpAddr::V4(Ipv4Addr::new(1, 0, 0, 1)), 443),
    SocketAddr::new(
        IpAddr::V6(Ipv6Addr::new(0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111)),
        443,
    ),
    SocketAddr::new(
        IpAddr::V6(Ipv6Addr::new(0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1001)),
        443,
    ),
];

const DOH_CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
const DOH_REQUEST_TIMEOUT: Duration = Duration::from_secs(4);
const SYSTEM_DNS_TIMEOUT: Duration = Duration::from_secs(4);
const TOTAL_TIMEOUT: Duration = Duration::from_secs(8);
const MIN_SECONDARY_QUERY_TIMEOUT: Duration = Duration::from_millis(250);

const MAX_DOH_RESPONSE_BYTES: u64 = 64 * 1024;
const MAX_ANSWER_RECORDS: usize = 128;
const USER_AGENT: &str = concat!("dsdpi/", env!("CARGO_PKG_VERSION"));

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RecordType {
    A,
    Aaaa,
}

impl RecordType {
    fn as_str(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::Aaaa => "AAAA",
        }
    }

    fn code(self) -> u64 {
        match self {
            Self::A => 1,
            Self::Aaaa => 28,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct IpSet {
    v4: BTreeSet<Ipv4Addr>,
    v6: BTreeSet<Ipv6Addr>,
}

impl IpSet {
    fn from_ips(ips: impl IntoIterator<Item = IpAddr>) -> Self {
        let mut set = Self::default();
        for ip in ips {
            match ip {
                IpAddr::V4(v4) => {
                    set.v4.insert(v4);
                }
                IpAddr::V6(v6) => {
                    set.v6.insert(v6);
                }
            }
        }
        set
    }

    fn is_empty(&self) -> bool {
        self.v4.is_empty() && self.v6.is_empty()
    }

    fn len(&self) -> usize {
        self.v4.len() + self.v6.len()
    }

    fn iter(&self) -> impl Iterator<Item = IpAddr> + '_ {
        self.v4
            .iter()
            .copied()
            .map(IpAddr::V4)
            .chain(self.v6.iter().copied().map(IpAddr::V6))
    }

    fn contains(&self, ip: IpAddr) -> bool {
        match ip {
            IpAddr::V4(v4) => self.v4.contains(&v4),
            IpAddr::V6(v6) => self.v6.contains(&v6),
        }
    }

    fn has_public(&self) -> bool {
        self.iter().any(|ip| !is_non_public_ip(ip))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DohAnswers {
    v4: Option<BTreeSet<Ipv4Addr>>,
    v6: Option<BTreeSet<Ipv6Addr>>,
}

impl DohAnswers {
    fn all_ips(&self) -> IpSet {
        IpSet {
            v4: self.v4.clone().unwrap_or_default(),
            v6: self.v6.clone().unwrap_or_default(),
        }
    }

    fn queried_family(&self, ip: IpAddr) -> bool {
        match ip {
            IpAddr::V4(_) => self.v4.is_some(),
            IpAddr::V6(_) => self.v6.is_some(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum SystemDnsOutcome {
    Resolved(IpSet),
    NoRecords,
    Failed,
    TimedOut,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum DohQueryResult {
    Records(Vec<IpAddr>),
    NxDomain,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum DohOutcome {
    Resolved(DohAnswers),
    NxDomain,
    NoRecords,
    Error(String),
}

pub fn check(host: &str) -> Result<String, String> {
    let domain = validate_host(host)?;
    let client = build_doh_client()?;
    let deadline = Instant::now() + TOTAL_TIMEOUT;

    let system_rx = spawn_system_dns(domain.clone());
    let doh_outcome = query_cloudflare_doh(&client, &domain, deadline);
    if let DohOutcome::Error(err) = doh_outcome {
        return Err(format!(
            "{domain}: Cloudflare DoH sorgulanamadı ({err}); DNS karşılaştırması tamamlanamadı."
        ));
    }

    let system_outcome = await_system_dns(system_rx, deadline);
    evaluate(&domain, &system_outcome, &doh_outcome)
}

fn validate_host(host: &str) -> Result<String, String> {
    let url = probe::target(host)?;
    let raw_host = url
        .host_str()
        .ok_or_else(|| "Geçerli bir alan adı gerekli.".to_owned())?;
    let normalized = raw_host.strip_suffix('.').unwrap_or(raw_host);
    if normalized.is_empty() {
        return Err("Geçerli bir alan adı gerekli.".to_owned());
    }
    Ok(normalized.to_ascii_lowercase())
}

fn build_doh_client() -> Result<Client, String> {
    Client::builder()
        .https_only(true)
        .http1_only()
        .no_proxy()
        .redirect(Policy::none())
        .connect_timeout(DOH_CONNECT_TIMEOUT)
        .timeout(DOH_REQUEST_TIMEOUT)
        .pool_max_idle_per_host(0)
        .user_agent(USER_AGENT)
        .resolve_to_addrs(DOH_HOST, &DOH_BOOTSTRAP_ADDRS)
        .build()
        .map_err(|err| format!("DoH istemcisi oluşturulamadı: {err}"))
}

fn build_doh_url(domain: &str, record_type: RecordType) -> Result<Url, String> {
    let mut url =
        Url::parse(DOH_ENDPOINT).map_err(|err| format!("DoH adresi oluşturulamadı: {err}"))?;
    url.query_pairs_mut()
        .append_pair("name", domain)
        .append_pair("type", record_type.as_str());
    Ok(url)
}

fn spawn_system_dns(domain: String) -> mpsc::Receiver<SystemDnsOutcome> {
    let (tx, rx) = mpsc::channel();
    // A failed spawn drops the sender, which the receiver reports as Failed.
    let _ = thread::Builder::new()
        .name("dsdpi-sys-dns".to_owned())
        .spawn(move || {
            let outcome = match (domain.as_str(), 443u16).to_socket_addrs() {
                Ok(addrs) => {
                    let ips = IpSet::from_ips(addrs.map(|addr| addr.ip()));
                    if ips.is_empty() {
                        SystemDnsOutcome::NoRecords
                    } else {
                        SystemDnsOutcome::Resolved(ips)
                    }
                }
                Err(_) => SystemDnsOutcome::Failed,
            };
            let _ = tx.send(outcome);
        });
    rx
}

fn await_system_dns(rx: mpsc::Receiver<SystemDnsOutcome>, deadline: Instant) -> SystemDnsOutcome {
    match rx.try_recv() {
        Ok(outcome) => return outcome,
        Err(mpsc::TryRecvError::Disconnected) => return SystemDnsOutcome::Failed,
        Err(mpsc::TryRecvError::Empty) => {}
    }

    let remaining = deadline
        .saturating_duration_since(Instant::now())
        .min(SYSTEM_DNS_TIMEOUT);
    if remaining.is_zero() {
        return SystemDnsOutcome::TimedOut;
    }

    match rx.recv_timeout(remaining) {
        Ok(outcome) => outcome,
        Err(mpsc::RecvTimeoutError::Timeout) => SystemDnsOutcome::TimedOut,
        Err(mpsc::RecvTimeoutError::Disconnected) => SystemDnsOutcome::Failed,
    }
}

fn query_cloudflare_doh(client: &Client, domain: &str, deadline: Instant) -> DohOutcome {
    let a_timeout = deadline
        .saturating_duration_since(Instant::now())
        .min(DOH_REQUEST_TIMEOUT);
    if a_timeout.is_zero() {
        return DohOutcome::Error("zaman aşımı".to_owned());
    }

    let a_result = query_doh_record(client, domain, RecordType::A, a_timeout);
    if matches!(a_result, DohQueryResult::NxDomain) {
        return DohOutcome::NxDomain;
    }

    let aaaa_remaining = deadline
        .saturating_duration_since(Instant::now())
        .min(DOH_REQUEST_TIMEOUT);
    let aaaa_result = if aaaa_remaining >= MIN_SECONDARY_QUERY_TIMEOUT {
        query_doh_record(client, domain, RecordType::Aaaa, aaaa_remaining)
    } else {
        DohQueryResult::Failed("zaman aşımı".to_owned())
    };

    combine_doh_results(a_result, aaaa_result)
}

fn query_doh_record(
    client: &Client,
    domain: &str,
    record_type: RecordType,
    timeout: Duration,
) -> DohQueryResult {
    let url = match build_doh_url(domain, record_type) {
        Ok(url) => url,
        Err(err) => return DohQueryResult::Failed(err),
    };

    let response = match client
        .get(url)
        .header(ACCEPT, "application/dns-json")
        .timeout(timeout)
        .send()
    {
        Ok(response) => response,
        Err(err) => {
            let reason = if err.is_timeout() {
                "zaman aşımı"
            } else if err.is_redirect() {
                "beklenmeyen yönlendirme"
            } else if err.is_connect() {
                "bağlantı kurulamadı"
            } else {
                "ağ hatası"
            };
            return DohQueryResult::Failed(reason.to_owned());
        }
    };

    if response.url().scheme() != "https"
        || response.url().host_str() != Some(DOH_HOST)
        || response.url().path() != "/dns-query"
    {
        return DohQueryResult::Failed("beklenmeyen DoH adresi".to_owned());
    }

    if response.status() != StatusCode::OK {
        return DohQueryResult::Failed(format!("HTTP {}", response.status().as_u16()));
    }

    if let Some(len) = response.content_length() {
        if len > MAX_DOH_RESPONSE_BYTES {
            return DohQueryResult::Failed("yanıt boyut sınırını aştı".to_owned());
        }
    }

    let initial_cap = response
        .content_length()
        .and_then(|len| usize::try_from(len).ok())
        .unwrap_or(0)
        .min(8 * 1024);
    let body = match read_bounded(response, MAX_DOH_RESPONSE_BYTES, initial_cap) {
        Ok(body) => body,
        Err(err) => return DohQueryResult::Failed(err),
    };

    match parse_doh_response(&body, record_type) {
        Ok(result) => result,
        Err(err) => DohQueryResult::Failed(err),
    }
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
        .map_err(|_| "yanıt okunamadı".to_owned())?;
    if buf.len() as u64 > max_bytes {
        return Err("yanıt boyut sınırını aştı".to_owned());
    }
    Ok(buf)
}

fn parse_doh_response(body: &[u8], expected: RecordType) -> Result<DohQueryResult, String> {
    let value: Value = serde_json::from_slice(body).map_err(|_| "yanıt okunamadı".to_owned())?;
    let obj = value
        .as_object()
        .ok_or_else(|| "geçersiz JSON yanıtı".to_owned())?;

    let status = obj
        .get("Status")
        .and_then(Value::as_u64)
        .ok_or_else(|| "Status alanı eksik".to_owned())?;

    if obj.get("TC").and_then(Value::as_bool) == Some(true) {
        return Err("kesilmiş DNS yanıtı".to_owned());
    }

    if status == 3 {
        return Ok(DohQueryResult::NxDomain);
    }
    if status != 0 {
        return Err(format!("DNS hata kodu {status}"));
    }

    let Some(answer) = obj.get("Answer") else {
        return Ok(DohQueryResult::Records(Vec::new()));
    };
    if answer.is_null() {
        return Ok(DohQueryResult::Records(Vec::new()));
    }
    let items = answer
        .as_array()
        .ok_or_else(|| "geçersiz Answer alanı".to_owned())?;
    if items.len() > MAX_ANSWER_RECORDS {
        return Err("çok fazla DNS kaydı".to_owned());
    }

    let mut ips = Vec::new();
    for item in items {
        let entry = item
            .as_object()
            .ok_or_else(|| "geçersiz kayıt biçimi".to_owned())?;
        let rr_type = entry
            .get("type")
            .and_then(Value::as_u64)
            .ok_or_else(|| "kayıt türü eksik".to_owned())?;
        if rr_type != expected.code() {
            continue;
        }
        let data = entry
            .get("data")
            .and_then(Value::as_str)
            .ok_or_else(|| "kayıt verisi eksik".to_owned())?
            .trim();
        let ip = match expected {
            RecordType::A => data
                .parse::<Ipv4Addr>()
                .map(IpAddr::V4)
                .map_err(|_| "geçersiz IPv4 kaydı".to_owned())?,
            RecordType::Aaaa => data
                .parse::<Ipv6Addr>()
                .map(IpAddr::V6)
                .map_err(|_| "geçersiz IPv6 kaydı".to_owned())?,
        };
        ips.push(ip);
    }

    Ok(DohQueryResult::Records(ips))
}

fn combine_doh_results(a: DohQueryResult, aaaa: DohQueryResult) -> DohOutcome {
    match (a, aaaa) {
        (DohQueryResult::NxDomain, _) => DohOutcome::NxDomain,
        (DohQueryResult::Records(v4), DohQueryResult::Records(v6)) => {
            let v4 = collect_v4(v4);
            let v6 = collect_v6(v6);
            if v4.is_empty() && v6.is_empty() {
                DohOutcome::NoRecords
            } else {
                DohOutcome::Resolved(DohAnswers {
                    v4: Some(v4),
                    v6: Some(v6),
                })
            }
        }
        (DohQueryResult::Records(v4), DohQueryResult::NxDomain) => {
            let v4 = collect_v4(v4);
            if v4.is_empty() {
                DohOutcome::NxDomain
            } else {
                DohOutcome::Resolved(DohAnswers {
                    v4: Some(v4),
                    v6: Some(BTreeSet::new()),
                })
            }
        }
        (DohQueryResult::Records(v4), DohQueryResult::Failed(err)) => {
            let v4 = collect_v4(v4);
            if v4.is_empty() {
                DohOutcome::Error(err)
            } else {
                DohOutcome::Resolved(DohAnswers {
                    v4: Some(v4),
                    v6: None,
                })
            }
        }
        (DohQueryResult::Failed(err), DohQueryResult::Records(v6)) => {
            let v6 = collect_v6(v6);
            if v6.is_empty() {
                DohOutcome::Error(err)
            } else {
                DohOutcome::Resolved(DohAnswers {
                    v4: None,
                    v6: Some(v6),
                })
            }
        }
        (DohQueryResult::Failed(_), DohQueryResult::NxDomain) => DohOutcome::NxDomain,
        (DohQueryResult::Failed(err), DohQueryResult::Failed(_)) => DohOutcome::Error(err),
    }
}

fn collect_v4(ips: Vec<IpAddr>) -> BTreeSet<Ipv4Addr> {
    ips.into_iter()
        .filter_map(|ip| match ip {
            IpAddr::V4(v4) => Some(v4),
            IpAddr::V6(_) => None,
        })
        .collect()
}

fn collect_v6(ips: Vec<IpAddr>) -> BTreeSet<Ipv6Addr> {
    ips.into_iter()
        .filter_map(|ip| match ip {
            IpAddr::V4(_) => None,
            IpAddr::V6(v6) => Some(v6),
        })
        .collect()
}

fn evaluate(domain: &str, system: &SystemDnsOutcome, doh: &DohOutcome) -> Result<String, String> {
    match doh {
        DohOutcome::Error(err) => Err(format!(
            "{domain}: Cloudflare DoH sorgulanamadı ({err}); DNS karşılaştırması tamamlanamadı."
        )),
        DohOutcome::NxDomain => Ok(match system {
            SystemDnsOutcome::Resolved(sys) => format!(
                "{domain}: Cloudflare DoH alan adını bulamadı (NXDOMAIN), Windows DNS ise {} döndürdü; yerel kayıt veya olası DNS yönlendirmesi olabilir.",
                format_ip_set(sys)
            ),
            SystemDnsOutcome::TimedOut => format!(
                "{domain}: Windows DNS zaman aşımına uğradı; Cloudflare DoH da alan adını bulamadı (NXDOMAIN)."
            ),
            SystemDnsOutcome::Failed | SystemDnsOutcome::NoRecords => format!(
                "{domain}: Alan adı Cloudflare DoH’da bulunamadı (NXDOMAIN); Windows DNS’in çözememesi olağandır."
            ),
        }),
        DohOutcome::NoRecords => Ok(match system {
            SystemDnsOutcome::Resolved(sys) => format!(
                "{domain}: Cloudflare DoH A/AAAA kaydı döndürmedi, Windows DNS ise {} döndürdü; yerel kayıt, önbellek veya olası DNS yönlendirmesi olabilir.",
                format_ip_set(sys)
            ),
            SystemDnsOutcome::TimedOut => format!(
                "{domain}: Windows DNS zaman aşımına uğradı; Cloudflare DoH da A/AAAA kaydı döndürmedi."
            ),
            SystemDnsOutcome::Failed | SystemDnsOutcome::NoRecords => format!(
                "{domain}: Cloudflare DoH A/AAAA kaydı döndürmedi; Windows DNS’ten adres alınamaması olağandır."
            ),
        }),
        DohOutcome::Resolved(doh_answers) => {
            let doh_all = doh_answers.all_ips();
            match system {
                SystemDnsOutcome::TimedOut => Ok(format!(
                    "{domain}: Windows DNS zaman aşımına uğradı, Cloudflare DoH ise {} döndürdü; olası DNS engellemesi veya yerel DNS sorunu olabilir.",
                    format_ip_set(&doh_all)
                )),
                SystemDnsOutcome::Failed | SystemDnsOutcome::NoRecords => Ok(format!(
                    "{domain}: Windows DNS adresi çözemedi, Cloudflare DoH ise {} döndürdü; olası DNS engellemesi veya yerel DNS sorunu olabilir.",
                    format_ip_set(&doh_all)
                )),
                SystemDnsOutcome::Resolved(sys) => {
                    evaluate_resolved_pair(domain, sys, doh_answers, &doh_all)
                }
            }
        }
    }
}

fn evaluate_resolved_pair(
    domain: &str,
    sys: &IpSet,
    doh_answers: &DohAnswers,
    doh_all: &IpSet,
) -> Result<String, String> {
    let unexpected_non_public: Vec<IpAddr> = sys
        .iter()
        .filter(|ip| {
            doh_answers.queried_family(*ip) && is_non_public_ip(*ip) && !doh_all.contains(*ip)
        })
        .collect();
    if !unexpected_non_public.is_empty() && doh_all.has_public() {
        return Ok(format!(
            "{domain}: Windows DNS özel/yerel IP döndürdü ({}), Cloudflare DoH ise genel IP veriyor ({}); olası DNS müdahalesi, yerel hosts veya ağ yönlendirmesi olabilir.",
            format_ip_slice(&unexpected_non_public),
            format_ip_set(doh_all)
        ));
    }

    let v4_queried = !sys.v4.is_empty() && doh_answers.v4.is_some();
    let v6_queried = !sys.v6.is_empty() && doh_answers.v6.is_some();
    if !v4_queried && !v6_queried {
        return Err(format!(
            "{domain}: Cloudflare DoH üzerinden eşleşen IP sürümü doğrulanamadı."
        ));
    }

    let v4_both_non_empty =
        !sys.v4.is_empty() && doh_answers.v4.as_ref().is_some_and(|set| !set.is_empty());
    let v6_both_non_empty =
        !sys.v6.is_empty() && doh_answers.v6.as_ref().is_some_and(|set| !set.is_empty());
    if !v4_both_non_empty && !v6_both_non_empty {
        return Ok(format!(
            "{domain}: Windows DNS ({}) ve Cloudflare DoH ({}) farklı IP sürümleri döndürdü; ağ geçidi (NAT64) veya DNS yapılandırmasından kaynaklanabilir.",
            format_ip_set(sys),
            format_ip_set(doh_all)
        ));
    }

    let v4_exact = sys.v4.is_empty() || doh_answers.v4.as_ref() == Some(&sys.v4);
    let v6_exact = sys.v6.is_empty() || doh_answers.v6.as_ref() == Some(&sys.v6);
    if v4_exact && v6_exact {
        return Ok(format!(
            "{domain}: Windows DNS ve Cloudflare DoH eşleşiyor ({}); belirgin DNS farkı görülmedi.",
            format_ip_set(sys)
        ));
    }

    let v4_shared = v4_both_non_empty
        && doh_answers
            .v4
            .as_ref()
            .is_some_and(|d| sys.v4.iter().any(|s| d.contains(s)));
    let v6_shared = v6_both_non_empty
        && doh_answers
            .v6
            .as_ref()
            .is_some_and(|d| sys.v6.iter().any(|s| d.contains(s)));
    let all_comparable_share_ip =
        (!v4_both_non_empty || v4_shared) && (!v6_both_non_empty || v6_shared);
    if all_comparable_share_ip {
        let shared: Vec<IpAddr> = sys.iter().filter(|ip| doh_all.contains(*ip)).collect();
        if !shared.is_empty() {
            return Ok(format!(
                "{domain}: Windows DNS ve Cloudflare DoH ortak IP döndürüyor ({}); belirgin DNS farkı görülmedi.",
                format_ip_slice(&shared)
            ));
        }
    }

    let v4_cdn_or_shared =
        !v4_both_non_empty || v4_shared || shares_v4_cdn_prefix(&sys.v4, doh_answers.v4.as_ref());
    let v6_cdn_or_shared =
        !v6_both_non_empty || v6_shared || shares_v6_cdn_prefix(&sys.v6, doh_answers.v6.as_ref());
    if v4_cdn_or_shared && v6_cdn_or_shared && shares_cdn_prefix(sys, doh_answers) {
        return Ok(format!(
            "{domain}: Windows DNS ({}) ve Cloudflare DoH ({}) aynı ağ bloğundan farklı IP döndürdü; bu çoğunlukla olağan CDN farkıdır.",
            format_ip_set(sys),
            format_ip_set(doh_all)
        ));
    }

    if sys.has_public() && doh_all.has_public() {
        Ok(format!(
            "{domain}: Windows DNS ({}) ve Cloudflare DoH ({}) farklı genel IP döndürdü; olağan CDN/bölgesel yönlendirme olabileceği gibi olası DNS yönlendirmesi de olabilir.",
            format_ip_set(sys),
            format_ip_set(doh_all)
        ))
    } else {
        Ok(format!(
            "{domain}: Windows DNS ({}) ve Cloudflare DoH ({}) farklı IP döndürdü; yerel kayıt veya olası DNS yönlendirmesi olabilir.",
            format_ip_set(sys),
            format_ip_set(doh_all)
        ))
    }
}

fn shares_v4_cdn_prefix(sys_v4: &BTreeSet<Ipv4Addr>, doh_v4: Option<&BTreeSet<Ipv4Addr>>) -> bool {
    doh_v4.is_some_and(|doh_v4| {
        sys_v4.iter().any(|s| {
            !is_non_public_v4(*s)
                && doh_v4
                    .iter()
                    .any(|d| !is_non_public_v4(*d) && s.octets()[..3] == d.octets()[..3])
        })
    })
}

fn shares_v6_cdn_prefix(sys_v6: &BTreeSet<Ipv6Addr>, doh_v6: Option<&BTreeSet<Ipv6Addr>>) -> bool {
    doh_v6.is_some_and(|doh_v6| {
        sys_v6.iter().any(|s| {
            !is_non_public_v6(*s)
                && doh_v6
                    .iter()
                    .any(|d| !is_non_public_v6(*d) && s.segments()[..3] == d.segments()[..3])
        })
    })
}

fn shares_cdn_prefix(sys: &IpSet, doh: &DohAnswers) -> bool {
    shares_v4_cdn_prefix(&sys.v4, doh.v4.as_ref()) || shares_v6_cdn_prefix(&sys.v6, doh.v6.as_ref())
}

fn is_non_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_non_public_v4(v4),
        IpAddr::V6(v6) => is_non_public_v6(v6),
    }
}

fn is_non_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    a == 0
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip.is_broadcast()
        || ip.is_documentation()
        || (a == 100 && (b & 0b1100_0000) == 64)
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (b & 0xfe) == 18)
        || a >= 240
}

fn nat64_embedded_v4(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    let seg = ip.segments();
    if seg[0] == 0x0064
        && seg[1] == 0xff9b
        && seg[2] == 0
        && seg[3] == 0
        && seg[4] == 0
        && seg[5] == 0
    {
        let [a, b] = seg[6].to_be_bytes();
        let [c, d] = seg[7].to_be_bytes();
        return Some(Ipv4Addr::new(a, b, c, d));
    }
    None
}

fn is_non_public_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped().or_else(|| nat64_embedded_v4(ip)) {
        return is_non_public_v4(v4);
    }
    let seg = ip.segments();
    let is_global_unicast = (seg[0] & 0xe000) == 0x2000;
    let is_documentation = seg[0] == 0x2001 && seg[1] == 0x0db8;
    !is_global_unicast || is_documentation
}

fn format_ip_set(ips: &IpSet) -> String {
    let mut iter = ips.iter();
    let Some(first) = iter.next() else {
        return "—".to_owned();
    };
    let extra = ips.len().saturating_sub(1);
    if extra == 0 {
        first.to_string()
    } else {
        format!("{first} (+{extra})")
    }
}

fn format_ip_slice(ips: &[IpAddr]) -> String {
    let Some(first) = ips.first() else {
        return "—".to_owned();
    };
    let extra = ips.len().saturating_sub(1);
    if extra == 0 {
        first.to_string()
    } else {
        format!("{first} (+{extra})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn ip_set(addrs: &[&str]) -> IpSet {
        IpSet::from_ips(addrs.iter().map(|s| s.parse::<IpAddr>().expect("valid IP")))
    }

    fn v4_set(addrs: &[&str]) -> BTreeSet<Ipv4Addr> {
        addrs
            .iter()
            .map(|s| s.parse::<Ipv4Addr>().expect("valid IPv4"))
            .collect()
    }

    fn v6_set(addrs: &[&str]) -> BTreeSet<Ipv6Addr> {
        addrs
            .iter()
            .map(|s| s.parse::<Ipv6Addr>().expect("valid IPv6"))
            .collect()
    }

    #[test]
    fn validate_host_accepts_and_normalizes_domains() {
        assert_eq!(validate_host("example.com").as_deref(), Ok("example.com"));
        assert_eq!(
            validate_host("  Example.COM.  ").as_deref(),
            Ok("example.com")
        );
        assert_eq!(
            validate_host("https://Sub.Example.COM/path?q=1").as_deref(),
            Ok("sub.example.com")
        );
    }

    #[test]
    fn check_rejects_invalid_hosts_before_network() {
        for invalid in [
            "",
            "   ",
            "http://example.com",
            "127.0.0.1",
            "[::1]",
            "localhost",
            "sub.localhost",
            "example.com:8443",
            "user@example.com",
            "intranet",
            "example..com",
        ] {
            assert!(
                check(invalid).is_err(),
                "expected check('{invalid}') to fail before network"
            );
        }
    }

    #[test]
    fn builds_doh_client_and_query_urls_offline() {
        assert!(build_doh_client().is_ok());

        let a_url = build_doh_url("example.com", RecordType::A).expect("A URL");
        assert_eq!(
            a_url.as_str(),
            "https://cloudflare-dns.com/dns-query?name=example.com&type=A"
        );

        let aaaa_url = build_doh_url("example.com", RecordType::Aaaa).expect("AAAA URL");
        assert_eq!(
            aaaa_url.as_str(),
            "https://cloudflare-dns.com/dns-query?name=example.com&type=AAAA"
        );
    }

    #[test]
    fn read_bounded_enforces_limit() {
        let within = read_bounded(Cursor::new(b"abcd".as_slice()), 4, 4).expect("exact limit");
        assert_eq!(within, b"abcd");

        let exceeded = read_bounded(Cursor::new(b"abcde".as_slice()), 4, 4);
        assert!(exceeded.is_err());
    }

    #[test]
    fn parses_doh_json_answers_and_errors() {
        let a_json = br#"{
            "Status": 0,
            "TC": false,
            "Answer": [
                {"name": "www.example.com.", "type": 5, "TTL": 300, "data": "cdn.example.net."},
                {"name": "cdn.example.net.", "type": 1, "TTL": 60, "data": "93.184.216.34"},
                {"name": "cdn.example.net.", "type": 1, "TTL": 60, "data": "93.184.216.35"}
            ]
        }"#;
        assert_eq!(
            parse_doh_response(a_json, RecordType::A),
            Ok(DohQueryResult::Records(vec![
                "93.184.216.34".parse().unwrap(),
                "93.184.216.35".parse().unwrap(),
            ]))
        );

        let aaaa_json = br#"{
            "Status": 0,
            "Answer": [
                {"name": "example.com.", "type": 28, "TTL": 300, "data": "2606:2800:220:1:248:1893:25c8:1946"}
            ]
        }"#;
        assert_eq!(
            parse_doh_response(aaaa_json, RecordType::Aaaa),
            Ok(DohQueryResult::Records(vec![
                "2606:2800:220:1:248:1893:25c8:1946".parse().unwrap()
            ]))
        );

        let empty_json = br#"{"Status": 0, "TC": false}"#;
        assert_eq!(
            parse_doh_response(empty_json, RecordType::Aaaa),
            Ok(DohQueryResult::Records(Vec::new()))
        );

        let nxdomain = br#"{"Status": 3}"#;
        assert_eq!(
            parse_doh_response(nxdomain, RecordType::A),
            Ok(DohQueryResult::NxDomain)
        );

        let servfail = br#"{"Status": 2}"#;
        assert!(parse_doh_response(servfail, RecordType::A).is_err());

        let truncated = br#"{"Status": 0, "TC": true}"#;
        assert!(parse_doh_response(truncated, RecordType::A).is_err());

        let truncated_nxdomain = br#"{"Status": 3, "TC": true}"#;
        assert!(parse_doh_response(truncated_nxdomain, RecordType::A).is_err());

        let bad_ip = br#"{"Status": 0, "Answer": [{"type": 1, "data": "not-an-ip"}]}"#;
        assert!(parse_doh_response(bad_ip, RecordType::A).is_err());

        assert!(parse_doh_response(b"<html>captive portal</html>", RecordType::A).is_err());
    }

    #[test]
    fn combines_doh_query_results_conservatively() {
        let a_ok = DohQueryResult::Records(vec!["93.184.216.34".parse().unwrap()]);
        let a_empty = DohQueryResult::Records(Vec::new());
        let v6_ok = DohQueryResult::Records(vec!["2606:4700:4700::1111".parse().unwrap()]);
        let v6_empty = DohQueryResult::Records(Vec::new());
        let failed = DohQueryResult::Failed("zaman aşımı".to_owned());

        assert_eq!(
            combine_doh_results(a_ok.clone(), failed.clone()),
            DohOutcome::Resolved(DohAnswers {
                v4: Some(v4_set(&["93.184.216.34"])),
                v6: None,
            })
        );
        assert_eq!(
            combine_doh_results(a_empty.clone(), v6_empty),
            DohOutcome::NoRecords
        );
        assert!(matches!(
            combine_doh_results(a_empty, failed.clone()),
            DohOutcome::Error(_)
        ));
        assert_eq!(
            combine_doh_results(failed, v6_ok),
            DohOutcome::Resolved(DohAnswers {
                v4: None,
                v6: Some(v6_set(&["2606:4700:4700::1111"])),
            })
        );
    }

    #[test]
    fn classifies_non_public_and_public_ips() {
        for non_public in [
            "0.0.0.0",
            "127.0.0.1",
            "10.0.0.1",
            "172.16.0.1",
            "192.168.1.1",
            "100.64.0.1",
            "169.254.1.1",
            "198.51.100.1",
            "::",
            "::1",
            "fc00::1",
            "fe80::1",
            "2001:db8::1",
            "::ffff:127.0.0.1",
        ] {
            let ip: IpAddr = non_public.parse().expect("valid IP");
            assert!(
                is_non_public_ip(ip),
                "expected {non_public} to be non-public"
            );
        }

        for public in [
            "1.1.1.1",
            "93.184.216.34",
            "162.159.135.232",
            "2606:4700:4700::1111",
            "2a00:1450:4001:828::200e",
            "::ffff:93.184.216.34",
        ] {
            let ip: IpAddr = public.parse().expect("valid IP");
            assert!(!is_non_public_ip(ip), "expected {public} to be public");
        }
    }

    #[test]
    fn evaluates_exact_match_and_partial_overlap() {
        let doh = DohOutcome::Resolved(DohAnswers {
            v4: Some(v4_set(&["93.184.216.34"])),
            v6: Some(v6_set(&["2606:2800:220:1:248:1893:25c8:1946"])),
        });
        let sys_v4_only = SystemDnsOutcome::Resolved(ip_set(&["93.184.216.34"]));
        let msg = evaluate("example.com", &sys_v4_only, &doh).expect("ok");
        assert!(msg.contains("eşleşiyor"));
        assert!(msg.contains("belirgin DNS farkı görülmedi"));

        let doh_pool = DohOutcome::Resolved(DohAnswers {
            v4: Some(v4_set(&["162.159.135.232", "162.159.136.232"])),
            v6: Some(BTreeSet::new()),
        });
        let sys_partial = SystemDnsOutcome::Resolved(ip_set(&["162.159.135.232"]));
        let msg = evaluate("discord.com", &sys_partial, &doh_pool).expect("ok");
        assert!(msg.contains("ortak IP"));
    }

    #[test]
    fn distinguishes_cdn_differences_from_possible_interference() {
        let doh_cdn = DohOutcome::Resolved(DohAnswers {
            v4: Some(v4_set(&["104.16.132.229"])),
            v6: Some(BTreeSet::new()),
        });
        let sys_same_prefix = SystemDnsOutcome::Resolved(ip_set(&["104.16.132.230"]));
        let same_block = evaluate("cloudflare.com", &sys_same_prefix, &doh_cdn).expect("ok");
        assert!(same_block.contains("aynı ağ bloğundan"));
        assert!(same_block.contains("olağan CDN"));

        let doh_far = DohOutcome::Resolved(DohAnswers {
            v4: Some(v4_set(&["142.250.187.206"])),
            v6: Some(BTreeSet::new()),
        });
        let sys_far = SystemDnsOutcome::Resolved(ip_set(&["172.217.17.142"]));
        let diff_public = evaluate("youtube.com", &sys_far, &doh_far).expect("ok");
        assert!(diff_public.contains("CDN"));
        assert!(diff_public.contains("olası DNS yönlendirmesi"));

        let sys_sinkhole = SystemDnsOutcome::Resolved(ip_set(&["0.0.0.0"]));
        let sinkhole = evaluate("discord.com", &sys_sinkhole, &doh_far).expect("ok");
        assert!(sinkhole.contains("özel/yerel IP"));
        assert!(sinkhole.contains("olası DNS müdahalesi"));

        let doh_local = DohOutcome::Resolved(DohAnswers {
            v4: Some(v4_set(&["127.0.0.1"])),
            v6: Some(BTreeSet::new()),
        });
        let sys_local = SystemDnsOutcome::Resolved(ip_set(&["127.0.0.1"]));
        let intentional_local = evaluate("localtest.me", &sys_local, &doh_local).expect("ok");
        assert!(intentional_local.contains("eşleşiyor"));
    }

    #[test]
    fn evaluates_failures_nxdomain_and_unverifiable_families() {
        let doh_ok = DohOutcome::Resolved(DohAnswers {
            v4: Some(v4_set(&["162.159.135.232"])),
            v6: Some(BTreeSet::new()),
        });
        let blocked = evaluate("discord.com", &SystemDnsOutcome::Failed, &doh_ok).expect("ok");
        assert!(blocked.contains("olası DNS engellemesi"));

        let timed_out = evaluate("discord.com", &SystemDnsOutcome::TimedOut, &doh_ok).expect("ok");
        assert!(timed_out.contains("zaman aşımına uğradı"));
        assert!(timed_out.contains("olası DNS engellemesi"));

        let both_missing = evaluate(
            "missing.example",
            &SystemDnsOutcome::Failed,
            &DohOutcome::NxDomain,
        )
        .expect("ok");
        assert!(both_missing.contains("NXDOMAIN"));
        assert!(both_missing.contains("olağandır"));

        let nxdomain_hijack = evaluate(
            "missing.example",
            &SystemDnsOutcome::Resolved(ip_set(&["195.175.254.2"])),
            &DohOutcome::NxDomain,
        )
        .expect("ok");
        assert!(nxdomain_hijack.contains("NXDOMAIN"));
        assert!(nxdomain_hijack.contains("olası DNS yönlendirmesi"));

        let doh_v4_only_v6_failed = DohOutcome::Resolved(DohAnswers {
            v4: Some(v4_set(&["93.184.216.34"])),
            v6: None,
        });
        let sys_v6_only = SystemDnsOutcome::Resolved(ip_set(&["2606:4700:4700::1111"]));
        assert!(evaluate("example.com", &sys_v6_only, &doh_v4_only_v6_failed).is_err());

        let doh_err = DohOutcome::Error("bağlantı kurulamadı".to_owned());
        assert!(evaluate("example.com", &SystemDnsOutcome::Failed, &doh_err).is_err());
    }

    #[test]
    fn avoids_false_certainty_on_unqueried_family_nat64_and_split_dual_stack() {
        let doh_v6_failed = DohOutcome::Resolved(DohAnswers {
            v4: Some(v4_set(&["93.184.216.34"])),
            v6: None,
        });
        let sys_private_v6 = SystemDnsOutcome::Resolved(ip_set(&["fc00::1"]));
        assert!(evaluate("example.com", &sys_private_v6, &doh_v6_failed).is_err());

        let doh_v4_only = DohOutcome::Resolved(DohAnswers {
            v4: Some(v4_set(&["93.184.216.34"])),
            v6: Some(BTreeSet::new()),
        });
        let sys_nat64_public = SystemDnsOutcome::Resolved(ip_set(&["64:ff9b::93.184.216.34"]));
        let nat64_msg = evaluate("example.com", &sys_nat64_public, &doh_v4_only).expect("ok");
        assert!(nat64_msg.contains("NAT64"));
        assert!(!nat64_msg.contains("özel/yerel IP"));

        let sys_nat64_private = SystemDnsOutcome::Resolved(ip_set(&["64:ff9b::127.0.0.1"]));
        let nat64_bad = evaluate("example.com", &sys_nat64_private, &doh_v4_only).expect("ok");
        assert!(nat64_bad.contains("özel/yerel IP"));

        let doh_dual = DohOutcome::Resolved(DohAnswers {
            v4: Some(v4_set(&["93.184.216.34"])),
            v6: Some(v6_set(&["2606:2800:220:1:248:1893:25c8:1946"])),
        });
        let sys_split_hijack = SystemDnsOutcome::Resolved(ip_set(&[
            "195.175.254.2",
            "2606:2800:220:1:248:1893:25c8:1946",
        ]));
        let split_msg = evaluate("example.com", &sys_split_hijack, &doh_dual).expect("ok");
        assert!(!split_msg.contains("belirgin DNS farkı görülmedi"));
        assert!(!split_msg.contains("çoğunlukla olağan CDN"));
        assert!(split_msg.contains("olası DNS yönlendirmesi"));
    }
}
