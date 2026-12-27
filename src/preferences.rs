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

fn domains(text: &str) -> Result<String, String> {
    let mut names = Vec::new();
    for raw in text
        .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .filter(|s| !s.is_empty())
    {
        let host = raw.trim_end_matches('.').to_ascii_lowercase();
        if !crate::probe::is_valid_domain(&host) || host.ends_with(".localhost") {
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
        let matches = |list: &str| {
            list.split(',').any(|name| {
                !name.is_empty()
                    && (host == name
                        || host
                            .strip_suffix(name)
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

    pub fn load() -> Result<Self, String> {
        let Some(raw) = read("ZapretLists")? else {
            return Ok(Self::default());
        };
        let saved: Self = serde_json::from_str(&raw).map_err(|_| "Site listeleri okunamadı.")?;
        Self::new(saved.enabled, &saved.include, &saved.exclude)
    }

    pub fn save(&self) -> Result<(), String> {
        write("ZapretLists", self)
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
    pub fn load() -> Result<Self, String> {
        let Some(raw) = read("WorkingProfiles")? else {
            return Ok(Self::default());
        };
        let result: Self =
            serde_json::from_str(&raw).map_err(|_| "Kayıtlı profiller okunamadı.")?;
        if result.0.len() > 6
            || result
                .0
                .iter()
                .any(|(_, host)| !crate::probe::is_valid_domain(host))
        {
            return Err("Geçersiz profil kaydı.".into());
        }
        Ok(result)
    }

    pub fn remember(
        &mut self,
        profiles: &[Profile],
        host: &str,
        full_scan: bool,
    ) -> Result<(), String> {
        let mut updated = Self(self.0.clone());
        updated.merge(profiles, host, full_scan);
        write("WorkingProfiles", &updated)?;
        *self = updated;
        Ok(())
    }

    fn merge(&mut self, profiles: &[Profile], host: &str, full_scan: bool) {
        self.0
            .retain(|(profile, site)| !profiles.contains(profile) && !(site == host && full_scan));
        self.0
            .extend(profiles.iter().map(|profile| (*profile, host.to_owned())));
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
}
