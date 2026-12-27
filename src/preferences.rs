use serde::{Deserialize, Serialize};
use windows_registry::CURRENT_USER;

use crate::engine::Profile;

const KEY: &str = r"Software\DSDPI";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Lists {
    pub enabled: bool,
    pub include: String,
    pub exclude: String,
}

fn normalize_host(host: &str) -> String {
    host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase()
}

fn is_valid_host(host: &str) -> bool {
    crate::probe::is_valid_domain(host) && !host.to_ascii_lowercase().ends_with(".localhost")
}

fn domains(text: &str) -> Result<String, String> {
    let mut names = Vec::new();
    for raw in text
        .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .filter(|s| !s.is_empty())
    {
        let host = normalize_host(raw);
        if !is_valid_host(&host) {
            return Err("Yalnızca alan adı yazın. Örnek: ornek.com, site.org".into());
        }
        if !names.contains(&host) {
            names.push(host);
        }
    }
    let joined = names.join(",");
    if joined.len() > 2048 {
        return Err("Her liste en fazla 2048 karakter olabilir.".into());
    }
    Ok(joined)
}

impl Lists {
    pub fn new(enabled: bool, include: &str, exclude: &str) -> Result<Self, String> {
        let include = domains(include)?;
        let exclude = domains(exclude)?;
        if enabled && include.is_empty() && exclude.is_empty() {
            return Err("En az bir alan adı girin veya filtreyi kapatın.".into());
        }
        Ok(Self {
            enabled,
            include,
            exclude,
        })
    }

    pub fn applies(&self, host: &str) -> bool {
        let host = normalize_host(host);
        let matches = |list: &str| {
            list.split(',').any(|name| {
                let name = normalize_host(name.trim());
                !name.is_empty()
                    && (host == name
                        || host
                            .strip_suffix(name.as_str())
                            .is_some_and(|prefix| prefix.ends_with('.')))
            })
        };
        !self.enabled
            || ((self.include.is_empty() || matches(&self.include)) && !matches(&self.exclude))
    }

    pub fn arguments(&self) -> Vec<String> {
        let mut flags = Vec::new();
        if self.enabled {
            if !self.include.is_empty() {
                flags.push(format!("--hostlist-domains={}", self.include));
            }
            if !self.exclude.is_empty() {
                flags.push(format!("--hostlist-exclude-domains={}", self.exclude));
            }
        }
        flags
    }

    fn parse(raw: &str) -> Result<Self, String> {
        let saved: Self = serde_json::from_str(raw).map_err(|_| "Site listeleri okunamadı.")?;
        Self::new(saved.enabled, &saved.include, &saved.exclude)
    }

    pub fn load() -> Result<Self, String> {
        let Some(raw) = read("ZapretLists")? else {
            return Ok(Self::default());
        };
        Self::parse(&raw)
    }

    pub fn save(&self) -> Result<(), String> {
        let normalized = Self::new(self.enabled, &self.include, &self.exclude)?;
        write("ZapretLists", &normalized)
    }
}

fn read(name: &str) -> Result<Option<String>, String> {
    match CURRENT_USER.open(KEY).and_then(|key| key.get_string(name)) {
        Ok(raw) => Ok(Some(raw)),
        Err(err) if err.code().0 as u32 == 0x80070002 => Ok(None),
        Err(_) => Err("Kullanıcı ayarları okunamadı.".into()),
    }
}

fn write(name: &str, data: &impl Serialize) -> Result<(), String> {
    let json = serde_json::to_string(data).map_err(|e| e.to_string())?;
    CURRENT_USER
        .create(KEY)
        .and_then(|key| key.set_string(name, json))
        .map_err(|_| "Ayarlar kaydedilemedi.".into())
}

#[derive(Default, Serialize, Deserialize)]
pub struct Working(pub Vec<(Profile, String)>);

impl Working {
    fn parse(raw: &str) -> Result<Self, String> {
        let mut result: Self =
            serde_json::from_str(raw).map_err(|_| "Kayıtlı profiller okunamadı.")?;
        if result.0.len() > 6 {
            return Err("Geçersiz profil kaydı.".into());
        }
        let mut seen = Vec::with_capacity(result.0.len());
        for (profile, host) in &mut result.0 {
            let current = *profile;
            if seen.contains(&current) {
                return Err("Geçersiz profil kaydı.".into());
            }
            seen.push(current);
            let normalized = host.to_ascii_lowercase();
            if !is_valid_host(&normalized) {
                return Err("Geçersiz profil kaydı.".into());
            }
            *host = normalized;
        }
        Ok(result)
    }

    pub fn load() -> Result<Self, String> {
        let Some(raw) = read("WorkingProfiles")? else {
            return Ok(Self::default());
        };
        Self::parse(&raw)
    }

    pub fn remember(
        &mut self,
        profiles: &[Profile],
        host: &str,
        full_scan: bool,
    ) -> Result<(), String> {
        let host = normalize_host(host);
        if !is_valid_host(&host) {
            return Err("Geçersiz profil kaydı.".into());
        }
        let mut updated = Self(self.0.clone());
        updated.merge(profiles, &host, full_scan);
        write("WorkingProfiles", &updated)?;
        *self = updated;
        Ok(())
    }

    fn merge(&mut self, profiles: &[Profile], host: &str, full_scan: bool) {
        let host = normalize_host(host);
        let mut unique = Vec::new();
        for &profile in profiles {
            if !unique.contains(&profile) {
                unique.push(profile);
            }
        }
        self.0.retain(|(profile, site)| {
            !unique.contains(profile) && !(full_scan && normalize_host(site) == host)
        });
        self.0
            .extend(unique.into_iter().map(|profile| (profile, host.clone())));
    }

    pub fn clear(&mut self) -> Result<(), String> {
        write("WorkingProfiles", &Self::default())?;
        self.0.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quick_results_merge_and_full_scan_replaces_only_matching_sites() {
        use crate::engine::{Level, Motor};
        let first = Profile::default();
        let second = Profile::new(Motor::Zapret, Level::Light);
        let mut saved = Working::default();
        saved.merge(&[first], "example.org", false);
        saved.merge(&[second], "example.org", false);
        assert_eq!(saved.0.len(), 2);
        saved.merge(&[first], "other.org", false);
        saved.merge(&[], "example.org", true);
        assert_eq!(saved.0, [(first, "other.org".to_owned())]);
    }

    #[test]
    fn filters_are_opt_in_and_match_domain_boundaries() {
        let lists = Lists::new(true, "Example.org, example.org", "ads.example.org").unwrap();
        assert!(lists.applies("www.example.org"));
        assert!(!lists.applies("badexample.org"));
        assert!(!lists.applies("cdn.ads.example.org"));
        assert_eq!(
            lists.arguments(),
            [
                "--hostlist-domains=example.org",
                "--hostlist-exclude-domains=ads.example.org"
            ]
        );
        assert!(
            Lists::new(false, "example.org", "")
                .unwrap()
                .arguments()
                .is_empty()
        );
        assert!(
            Lists::new(true, "", "ads.example.org")
                .unwrap()
                .applies("other.org")
        );
        assert!(Lists::new(true, "--new", "").is_err());
        assert!(Lists::new(true, "", "").is_err());
    }

    #[test]
    fn filters_normalize_case_and_trailing_dot_and_reject_double_dots() {
        let lists = Lists::new(true, "Example.org.", "ads.example.org.").unwrap();
        assert!(lists.applies("EXAMPLE.ORG"));
        assert!(lists.applies("www.Example.org."));
        assert!(!lists.applies("ADS.EXAMPLE.ORG"));
        assert!(!lists.applies("cdn.ads.example.org."));
        assert!(
            !Lists::new(true, "", "ads.example.org")
                .unwrap()
                .applies("ADS.EXAMPLE.ORG.")
        );
        assert!(Lists::new(true, "example.org..", "").is_err());
        assert!(Lists::new(true, "sub.localhost", "").is_err());
    }

    #[test]
    fn working_deduplicates_profiles_normalizes_hosts_and_rejects_invalid_records() {
        use crate::engine::{Level, Motor};
        let first = Profile::default();
        let second = Profile::new(Motor::Zapret, Level::Light);

        let mut saved = Working::default();
        saved.merge(&[first, first, second], "Example.ORG.", false);
        assert_eq!(
            saved.0,
            [
                (first, "example.org".to_owned()),
                (second, "example.org".to_owned()),
            ]
        );
        saved.merge(&[], "EXAMPLE.ORG", true);
        assert!(saved.0.is_empty());

        assert!(saved.remember(&[first], "bad..example.org", false).is_err());
        assert!(saved.remember(&[first], "sub.localhost", false).is_err());
        assert!(saved.0.is_empty());

        let duplicate = serde_json::to_string(&Working(vec![
            (first, "a.example.org".to_owned()),
            (first, "b.example.org".to_owned()),
        ]))
        .unwrap();
        assert!(Working::parse(&duplicate).is_err());

        let localhost =
            serde_json::to_string(&Working(vec![(first, "sub.localhost".to_owned())])).unwrap();
        assert!(Working::parse(&localhost).is_err());

        let mixed_case =
            serde_json::to_string(&Working(vec![(first, "Example.ORG".to_owned())])).unwrap();
        let parsed = Working::parse(&mixed_case).unwrap();
        assert_eq!(parsed.0, [(first, "example.org".to_owned())]);
    }
}
