//! Windchill connection settings, read from the environment at startup.
//!
//! `WINDCHILL_URL` empty or unset = Windchill is off (the default). When it is
//! set, the service account must be set too: a half-configured connection stops
//! startup rather than running without the sync people expect.

use std::time::Duration;

use url::Url;

/// Scheduled syncs run this often unless `WINDCHILL_SYNC_MINUTES` says otherwise.
pub const DEFAULT_SYNC_MINUTES: u64 = 60;
/// Each request to Windchill gives up after this long.
pub const DEFAULT_TIMEOUT_SECS: u64 = 20;
/// Windchill REST Services' OData root under the Windchill web app.
pub const DEFAULT_ODATA_PATH: &str = "servlet/odata";

#[derive(Clone)]
pub struct WindchillConfig {
    /// The Windchill web app, e.g. `https://plm.example.com/Windchill`.
    pub base_url: Url,
    /// OData root relative to `base_url` (`servlet/odata`, or `servlet/odata/v5`
    /// to pin a WRS API version).
    pub odata_path: String,
    /// Read-only service account.
    pub username: String,
    pub password: String,
    /// Where people's browsers open Windchill pages (defaults to `base_url`;
    /// differs when the API reaches Windchill by an internal name).
    pub link_base: Url,
    /// Minutes between scheduled syncs; 0 = only "Sync now".
    pub sync_minutes: u64,
    pub timeout: Duration,
}

// The password never appears in logs or debug output.
impl std::fmt::Debug for WindchillConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WindchillConfig")
            .field("base_url", &self.base_url.as_str())
            .field("odata_path", &self.odata_path)
            .field("username", &self.username)
            .field("password", &"<hidden>")
            .field("link_base", &self.link_base.as_str())
            .field("sync_minutes", &self.sync_minutes)
            .finish()
    }
}

impl WindchillConfig {
    pub fn from_env() -> anyhow::Result<Option<Self>> {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    /// `None` when `WINDCHILL_URL` is empty: Windchill is off.
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> anyhow::Result<Option<Self>> {
        let value = |key: &str| {
            get(key)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let Some(raw_url) = value("WINDCHILL_URL") else {
            return Ok(None);
        };
        let base_url = parse_base(&raw_url, "WINDCHILL_URL")?;
        let required = |key: &str| {
            value(key).ok_or_else(|| {
                anyhow::anyhow!(
                    "{key} must be set when WINDCHILL_URL is set (see docs/windchill-setup.md)"
                )
            })
        };
        let username = required("WINDCHILL_USER")?;
        // Not trimmed: a password may legitimately end in a space.
        let password = get("WINDCHILL_PASSWORD")
            .filter(|p| !p.is_empty())
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "WINDCHILL_PASSWORD must be set when WINDCHILL_URL is set (see docs/windchill-setup.md)"
                )
            })?;
        let link_base = match value("WINDCHILL_LINK_URL") {
            Some(link) => parse_base(&link, "WINDCHILL_LINK_URL")?,
            None => base_url.clone(),
        };
        let odata_path = value("WINDCHILL_ODATA_PATH")
            .unwrap_or_else(|| DEFAULT_ODATA_PATH.to_string())
            .trim_matches('/')
            .to_string();
        if odata_path.is_empty()
            || !odata_path
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '/' || c == '_' || c == '-')
        {
            anyhow::bail!("WINDCHILL_ODATA_PATH must be a path such as servlet/odata");
        }
        let sync_minutes = match value("WINDCHILL_SYNC_MINUTES") {
            None => DEFAULT_SYNC_MINUTES,
            Some(m) => m
                .parse::<u64>()
                .ok()
                .filter(|m| *m <= 7 * 24 * 60)
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "WINDCHILL_SYNC_MINUTES must be a whole number of minutes (0 = no schedule)"
                    )
                })?,
        };
        let timeout_secs = match value("WINDCHILL_TIMEOUT_SECS") {
            None => DEFAULT_TIMEOUT_SECS,
            Some(s) => s
                .parse::<u64>()
                .ok()
                .filter(|s| (1..=120).contains(s))
                .ok_or_else(|| anyhow::anyhow!("WINDCHILL_TIMEOUT_SECS must be 1 to 120"))?,
        };
        Ok(Some(WindchillConfig {
            base_url,
            odata_path,
            username,
            password,
            link_base,
            sync_minutes,
            timeout: Duration::from_secs(timeout_secs),
        }))
    }

    /// The OData root, always ending in `/`.
    pub fn odata_root(&self) -> Url {
        let mut root = self.base_url.clone();
        root.set_path(&format!(
            "{}/{}/",
            self.base_url.path().trim_end_matches('/'),
            self.odata_path
        ));
        root
    }

    /// The Windchill page for an object, opened from the app in a new tab.
    pub fn object_page(&self, object_id: &str) -> String {
        let mut page = self.link_base.clone();
        page.set_path(&format!(
            "{}/app/",
            self.link_base.path().trim_end_matches('/')
        ));
        let oid: String = url::form_urlencoded::byte_serialize(object_id.as_bytes()).collect();
        format!("{}#ptc1/tcomp/infoPage?oid={}", page, oid)
    }

    /// Host (and port) only, for showing which Windchill the app talks to.
    pub fn server_label(&self) -> String {
        match (self.base_url.host_str(), self.base_url.port()) {
            (Some(h), Some(p)) => format!("{h}:{p}"),
            (Some(h), None) => h.to_string(),
            _ => self.base_url.to_string(),
        }
    }
}

fn parse_base(raw: &str, key: &str) -> anyhow::Result<Url> {
    let url =
        Url::parse(raw).map_err(|e| anyhow::anyhow!("{key} is not a valid URL ({e}): {raw}"))?;
    if url.scheme() != "https" && url.scheme() != "http" {
        anyhow::bail!("{key} must start with https:// (or http:// for a local stand-in)");
    }
    if url.username() != "" || url.password().is_some() {
        anyhow::bail!(
            "{key} must not contain credentials; use WINDCHILL_USER and WINDCHILL_PASSWORD"
        );
    }
    if url.query().is_some() || url.fragment().is_some() {
        anyhow::bail!("{key} must not have a query or fragment");
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn cfg(pairs: &[(&str, &str)]) -> anyhow::Result<Option<WindchillConfig>> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        WindchillConfig::from_lookup(|k| map.get(k).cloned())
    }

    #[test]
    fn off_when_url_empty() {
        assert!(cfg(&[]).unwrap().is_none());
        assert!(cfg(&[("WINDCHILL_URL", "  ")]).unwrap().is_none());
    }

    #[test]
    fn needs_service_account() {
        let err = cfg(&[("WINDCHILL_URL", "https://plm.example.com/Windchill")])
            .err()
            .unwrap();
        assert!(err.to_string().contains("WINDCHILL_USER"));
        let err = cfg(&[
            ("WINDCHILL_URL", "https://plm.example.com/Windchill"),
            ("WINDCHILL_USER", "svc"),
        ])
        .err()
        .unwrap();
        assert!(err.to_string().contains("WINDCHILL_PASSWORD"));
    }

    #[test]
    fn rejects_bad_values() {
        let base = [("WINDCHILL_USER", "svc"), ("WINDCHILL_PASSWORD", "pw")];
        let with = |extra: (&str, &str)| {
            let mut v = base.to_vec();
            v.push(extra);
            if extra.0 != "WINDCHILL_URL" {
                v.push(("WINDCHILL_URL", "https://plm.example.com/Windchill"));
            }
            cfg(&v)
        };
        assert!(with(("WINDCHILL_URL", "ftp://x/Windchill")).is_err());
        assert!(with(("WINDCHILL_URL", "https://u:p@x/Windchill")).is_err());
        assert!(with(("WINDCHILL_URL", "not a url")).is_err());
        assert!(with(("WINDCHILL_SYNC_MINUTES", "soon")).is_err());
        assert!(with(("WINDCHILL_ODATA_PATH", "../../x?y")).is_err());
        assert!(with(("WINDCHILL_TIMEOUT_SECS", "0")).is_err());
    }

    #[test]
    fn builds_urls() {
        let c = cfg(&[
            ("WINDCHILL_URL", "https://plm.example.com/Windchill/"),
            ("WINDCHILL_USER", "svc"),
            ("WINDCHILL_PASSWORD", "pw"),
            ("WINDCHILL_SYNC_MINUTES", "15"),
        ])
        .unwrap()
        .unwrap();
        assert_eq!(
            c.odata_root().as_str(),
            "https://plm.example.com/Windchill/servlet/odata/"
        );
        assert_eq!(
            c.object_page("OR:wt.part.WTPart:601168"),
            "https://plm.example.com/Windchill/app/#ptc1/tcomp/infoPage?oid=OR%3Awt.part.WTPart%3A601168"
        );
        assert_eq!(c.sync_minutes, 15);
        assert_eq!(c.server_label(), "plm.example.com");
        assert!(!format!("{:?}", c).contains("pw\""));
    }
}
