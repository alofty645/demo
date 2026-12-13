//! Read-only client for Windchill REST Services (WRS), PTC's OData v4 API.
//!
//! Only GET requests are made, with HTTP basic authentication as a read-only
//! service account. Every value that goes into an OData `$filter` is checked
//! (object numbers) or escaped (search text) first.
//!
//! Property names follow PTC's documented WRS examples (`ID`, `Number`, `Name`,
//! `Revision`, `Version`, `State { Value, Display }`, `CreatedOn`,
//! `LastModified`). `CreatedBy`/`ModifiedBy` and the change notice navigation
//! (`ResultedByChangeObjects`) are our best reading of the docs and are listed
//! as things to confirm in `docs/windchill-setup.md`.

use std::cmp::Ordering;

use serde_json::Value;
use url::Url;

use super::config::WindchillConfig;
use super::ObjectKind;

/// The most results one search returns.
pub const MAX_SEARCH: usize = 25;

/// Why a Windchill request failed. Messages are safe to show to people: they
/// never carry the service account's password or Windchill's response body.
#[derive(Debug, thiserror::Error)]
pub enum WcError {
    #[error("Windchill refused the service account (check WINDCHILL_USER and WINDCHILL_PASSWORD)")]
    Unauthorized,
    #[error("Windchill could not be reached: {0}")]
    Unreachable(String),
    #[error("Windchill answered with an error: {0}")]
    Upstream(String),
}

impl WcError {
    /// Errors that will fail every request in a run, so a sync stops early.
    pub fn is_fatal(&self) -> bool {
        matches!(self, WcError::Unauthorized | WcError::Unreachable(_))
    }
}

/// One Windchill object as the app keeps it.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct WcObject {
    pub kind: ObjectKind,
    /// Windchill's object reference, e.g. `OR:wt.part.WTPart:601168`. It changes
    /// with each new iteration; the number does not.
    pub id: String,
    pub number: String,
    pub name: String,
    /// Revision and iteration, e.g. `B.2`
    pub revision: String,
    /// Lifecycle state as Windchill displays it, e.g. `In Work`
    pub state: String,
    pub created_by: Option<String>,
    pub modified_by: Option<String>,
    /// ISO date-time of the last change in Windchill
    pub last_modified: Option<String>,
    /// Number of the most recent change notice that changed this object
    pub change_notice: Option<String>,
}

impl WcObject {
    /// Property values for the mirrored record (keys are the Windchill table's columns).
    pub fn properties(&self) -> Value {
        let mut props = serde_json::Map::new();
        let mut put = |k: &str, v: Option<&String>| {
            if let Some(v) = v.filter(|v| !v.trim().is_empty()) {
                props.insert(k.to_string(), Value::String(v.clone()));
            }
        };
        put("name", Some(&self.name));
        put("wc_revision", Some(&self.revision));
        put("state", Some(&self.state));
        put("wc_created_by", self.created_by.as_ref());
        put("wc_modified_by", self.modified_by.as_ref());
        put("wc_modified", self.last_modified.as_ref());
        if self.kind != ObjectKind::ChangeNotice {
            put("change_notice", self.change_notice.as_ref());
        }
        Value::Object(props)
    }
}

/// A row's lifecycle state key (`State.Value`, e.g. `RELEASED`), upper case.
fn state_key(v: &Value) -> String {
    match v.get("State") {
        Some(Value::Object(o)) => o.get("Value").and_then(Value::as_str),
        Some(Value::String(s)) => Some(s.as_str()),
        _ => None,
    }
    .unwrap_or_default()
    .to_uppercase()
}

/// Rows asked for per page when listing a set.
const SET_PAGE: usize = 200;

/// Which Windchill objects a scheduled pull copies in. Each part that is set
/// must match; none set means every object of the kind.
#[derive(Debug, Clone, Default)]
pub struct SetFilter {
    pub number_prefix: Option<String>,
    pub name_contains: Option<String>,
    /// Lifecycle state key, e.g. `RELEASED`
    pub state: Option<String>,
}

impl SetFilter {
    /// The OData `$filter` for number and name, terms joined by `and`. The
    /// state is checked on each number's latest version after reading.
    pub fn odata(&self) -> String {
        let mut terms = Vec::new();
        if let Some(p) = &self.number_prefix {
            terms.push(format!("startswith(Number,{})", odata_string(p)));
        }
        if let Some(n) = &self.name_contains {
            terms.push(format!("contains(Name,{})", odata_string(n)));
        }
        terms.join(" and ")
    }
}

/// Object numbers people type or paste. Restricting the characters keeps
/// them safe to put in a `$filter`, whatever Windchill's numbering scheme.
pub fn valid_number(number: &str) -> bool {
    let n = number.trim();
    !n.is_empty()
        && n.len() <= 64
        && n.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | ' '))
}

/// An OData string literal: single quotes doubled, wrapped in quotes.
pub fn odata_string(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

pub struct WindchillClient {
    pub config: WindchillConfig,
    http: reqwest::Client,
}

impl WindchillClient {
    pub fn new(config: WindchillConfig) -> anyhow::Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(config.timeout)
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(WindchillClient { config, http })
    }

    fn entity_url(&self, kind: ObjectKind) -> Url {
        self.config
            .odata_root()
            .join(kind.entity_set())
            .expect("entity set paths are valid")
    }

    async fn get_json(&self, url: Url) -> Result<Value, WcError> {
        let res = self
            .http
            .get(url)
            .basic_auth(&self.config.username, Some(&self.config.password))
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|e| WcError::Unreachable(describe(e)))?;
        let status = res.status();
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            return Err(WcError::Unauthorized);
        }
        if !status.is_success() {
            return Err(WcError::Upstream(format!("HTTP {}", status.as_u16())));
        }
        res.json::<Value>()
            .await
            .map_err(|_| WcError::Upstream("the response was not OData JSON".into()))
    }

    async fn query(
        &self,
        kind: ObjectKind,
        filter: &str,
        top: usize,
    ) -> Result<Vec<Value>, WcError> {
        let mut url = self.entity_url(kind);
        url.query_pairs_mut()
            .append_pair("$filter", filter)
            .append_pair("$top", &top.to_string());
        let body = self.get_json(url).await?;
        Ok(body
            .get("value")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default())
    }

    /// The current version of the object with this number, or `None` if
    /// Windchill has no such object (or the service account can't see it).
    pub async fn get_by_number(
        &self,
        kind: ObjectKind,
        number: &str,
    ) -> Result<Option<WcObject>, WcError> {
        let number = number.trim();
        if !valid_number(number) {
            return Ok(None);
        }
        let filter = format!("Number eq {}", odata_string(number));
        let rows = self.query(kind, &filter, 50).await?;
        let Some(latest) = rows
            .iter()
            .filter_map(|v| parse_object(kind, v))
            .filter(|o| o.number.eq_ignore_ascii_case(number))
            .max_by(|a, b| compare_versions(&a.revision, &b.revision))
        else {
            return Ok(None);
        };
        let mut latest = latest;
        if kind != ObjectKind::ChangeNotice {
            latest.change_notice = self.latest_change_notice(kind, &latest.id).await;
        }
        Ok(Some(latest))
    }

    /// Objects whose number starts with, or name contains, `text`; one entry
    /// per number (its latest version), numbers first.
    pub async fn search(
        &self,
        kind: ObjectKind,
        text: &str,
        limit: usize,
    ) -> Result<Vec<WcObject>, WcError> {
        let text: String = text
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(64)
            .collect();
        let limit = limit.clamp(1, MAX_SEARCH);
        let filter = if text.is_empty() {
            // Windchill has no "everything" filter that stays cheap; list a page.
            String::new()
        } else {
            let lit = odata_string(&text);
            format!("startswith(Number,{lit}) or contains(Name,{lit})")
        };
        let rows = if filter.is_empty() {
            let mut url = self.entity_url(kind);
            url.query_pairs_mut()
                .append_pair("$top", &(limit * 2).to_string());
            let body = self.get_json(url).await?;
            body.get("value")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        } else {
            self.query(kind, &filter, limit * 4).await?
        };
        let mut latest: Vec<WcObject> = Vec::new();
        for obj in rows.iter().filter_map(|v| parse_object(kind, v)) {
            match latest.iter_mut().find(|o| o.number == obj.number) {
                Some(existing) => {
                    if compare_versions(&obj.revision, &existing.revision) == Ordering::Greater {
                        *existing = obj;
                    }
                }
                None => latest.push(obj),
            }
        }
        let needle = text.to_lowercase();
        latest.sort_by(|a, b| {
            let a_num = a.number.to_lowercase().starts_with(&needle);
            let b_num = b.number.to_lowercase().starts_with(&needle);
            b_num.cmp(&a_num).then_with(|| a.number.cmp(&b.number))
        });
        latest.truncate(limit);
        Ok(latest)
    }

    /// Every object in a set (number prefix, name text, lifecycle state key;
    /// all given ones must match), latest version per number, up to `max`
    /// numbers. Follows Windchill's server-side paging (`@odata.nextLink`),
    /// or pages with `$skip` when the server returns full pages without one.
    /// At most 200 pages.
    pub async fn list_set(
        &self,
        kind: ObjectKind,
        set: &SetFilter,
        max: usize,
    ) -> Result<Vec<WcObject>, WcError> {
        // The state is checked on each number's latest version here, not in
        // the query: an older released version must not stand in for a
        // newer one that is in work
        let filter = set.odata();
        let want_state = set.state.as_deref().map(str::to_uppercase);
        let cap = if want_state.is_some() {
            usize::MAX
        } else {
            max
        };
        let mut latest: Vec<WcObject> = Vec::new();
        let mut keys: Vec<String> = Vec::new();
        let mut index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        let mut skip = 0usize;
        let mut next: Option<Url> = None;
        // Bounded: each page can repeat older versions of the same numbers
        for _ in 0..200 {
            let url = match next.take() {
                Some(url) => url,
                None => {
                    let mut url = self.entity_url(kind);
                    {
                        let mut q = url.query_pairs_mut();
                        if !filter.is_empty() {
                            q.append_pair("$filter", &filter);
                        }
                        q.append_pair("$top", &SET_PAGE.to_string());
                        if skip > 0 {
                            q.append_pair("$skip", &skip.to_string());
                        }
                    }
                    url
                }
            };
            let body = self.get_json(url).await?;
            let rows = body
                .get("value")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for row in &rows {
                let Some(obj) = parse_object(kind, row) else {
                    continue;
                };
                let key = state_key(row);
                match index.get(&obj.number) {
                    Some(&i) => {
                        if compare_versions(&obj.revision, &latest[i].revision) == Ordering::Greater
                        {
                            latest[i] = obj;
                            keys[i] = key;
                        }
                    }
                    None => {
                        if latest.len() >= cap {
                            continue;
                        }
                        index.insert(obj.number.clone(), latest.len());
                        latest.push(obj);
                        keys.push(key);
                    }
                }
            }
            // Only follow links back to the same Windchill
            let link = body
                .get("@odata.nextLink")
                .and_then(Value::as_str)
                .and_then(|l| self.config.odata_root().join(l).ok())
                .filter(|u| u.origin() == self.config.odata_root().origin());
            match link {
                Some(link) => next = Some(link),
                None if rows.len() >= SET_PAGE => skip += rows.len(),
                None => break,
            }
            // Enough numbers: stop after this page (a later page could hold
            // a newer version of one of them only on unusual server ordering)
            if latest.len() >= cap {
                break;
            }
        }
        if let Some(want) = want_state {
            latest = latest
                .into_iter()
                .zip(keys)
                .filter(|(o, k)| *k == want || o.state.to_uppercase() == want)
                .map(|(o, _)| o)
                .collect();
            latest.truncate(max);
        }
        Ok(latest)
    }

    /// Fills in the object's latest change notice (parts and documents).
    pub async fn with_change_notice(&self, mut object: WcObject) -> WcObject {
        if object.kind != ObjectKind::ChangeNotice {
            object.change_notice = self.latest_change_notice(object.kind, &object.id).await;
        }
        object
    }

    /// The newest change notice that resulted in this object, if Windchill
    /// lists one. Best effort: a Windchill that doesn't offer the navigation
    /// (or refuses it) just leaves the column empty.
    async fn latest_change_notice(&self, kind: ObjectKind, object_id: &str) -> Option<String> {
        let path = format!(
            "{}({})/ResultedByChangeObjects",
            kind.entity_set(),
            percent(&odata_string(object_id))
        );
        let Ok(url) = self.config.odata_root().join(&path) else {
            return None;
        };
        let body = match self.get_json(url).await {
            Ok(body) => body,
            Err(e) => {
                tracing::debug!("No change notices for {object_id}: {e}");
                return None;
            }
        };
        body.get("value")
            .and_then(Value::as_array)?
            .iter()
            .filter(|v| {
                v.get("@odata.type")
                    .and_then(Value::as_str)
                    .is_none_or(|t| t.contains("ChangeNotice"))
            })
            .filter_map(|v| {
                let number = v.get("Number")?.as_str()?.to_string();
                let when = text(v, "LastModified")
                    .or_else(|| text(v, "CreatedOn"))
                    .unwrap_or_default();
                Some((when, number))
            })
            .max()
            .map(|(_, number)| number)
    }

    /// Checks that Windchill answers and accepts the service account.
    pub async fn ping(&self) -> Result<(), WcError> {
        let mut url = self.entity_url(ObjectKind::Part);
        url.query_pairs_mut().append_pair("$top", "1");
        self.get_json(url).await.map(|_| ())
    }
}

/// Percent-encodes one path segment (OData keys contain `'`, `:` and `(`).
fn percent(segment: &str) -> String {
    segment
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'~'
            | b'('
            | b')'
            | b'\''
            | b':' => (b as char).to_string(),
            _ => format!("%{:02X}", b),
        })
        .collect()
}

fn describe(e: reqwest::Error) -> String {
    if e.is_timeout() {
        "timed out".into()
    } else if e.is_connect() {
        "connection failed".into()
    } else {
        // Without the URL: it carries nothing secret, but keep messages short.
        e.without_url().to_string()
    }
}

fn text(v: &Value, key: &str) -> Option<String> {
    match v.get(key)? {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Object(o) => o
            .get("Display")
            .or_else(|| o.get("Value"))
            .or_else(|| o.get("Name"))
            .and_then(Value::as_str)
            .map(str::to_string),
        _ => None,
    }
}

/// One OData entity as a [`WcObject`]; `None` if it lacks a number.
pub fn parse_object(kind: ObjectKind, v: &Value) -> Option<WcObject> {
    let number = text(v, "Number")?;
    let revision = text(v, "Version")
        .map(|v| v.split_whitespace().next().unwrap_or_default().to_string())
        .or_else(|| text(v, "Revision"))
        .unwrap_or_default();
    Some(WcObject {
        kind,
        id: text(v, "ID").unwrap_or_default(),
        name: text(v, "Name").unwrap_or_else(|| number.clone()),
        number,
        revision,
        state: text(v, "State").unwrap_or_default(),
        created_by: text(v, "CreatedBy"),
        modified_by: text(v, "ModifiedBy"),
        last_modified: text(v, "LastModified"),
        change_notice: None,
    })
}

/// Orders Windchill versions such as `A.3`, `B.1`, `AA.1`: revision letters
/// by length then alphabet, then iteration by number.
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    fn split(v: &str) -> (&str, u64) {
        match v.split_once('.') {
            Some((rev, it)) => (rev, it.parse().unwrap_or(0)),
            None => (v, 0),
        }
    }
    let (ra, ia) = split(a);
    let (rb, ib) = split(b);
    ra.len()
        .cmp(&rb.len())
        .then_with(|| ra.cmp(rb))
        .then_with(|| ia.cmp(&ib))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn versions_order() {
        assert_eq!(compare_versions("A.3", "B.1"), Ordering::Less);
        assert_eq!(compare_versions("B.10", "B.9"), Ordering::Greater);
        assert_eq!(compare_versions("Z.1", "AA.1"), Ordering::Less);
        assert_eq!(compare_versions("1", "2"), Ordering::Less);
    }

    #[test]
    fn numbers_and_literals() {
        assert!(valid_number("BRK-1001"));
        assert!(valid_number("0000019103"));
        assert!(!valid_number("x' or Name ne 'y"));
        assert!(!valid_number(""));
        assert!(!valid_number(&"9".repeat(65)));
        assert_eq!(odata_string("O'Brien"), "'O''Brien'");
    }

    #[test]
    fn parses_wrs_part() {
        let v = json!({
            "ID": "OR:wt.part.WTPart:601168", "Number": "0000019103", "Name": "BatchPart1",
            "Revision": "A", "Version": "A.1 (Design)",
            "State": { "Value": "INWORK", "Display": "In Work" },
            "CreatedBy": "Sam Lee", "LastModified": "2010-04-20T08:32:51Z"
        });
        let o = parse_object(ObjectKind::Part, &v).unwrap();
        assert_eq!(o.revision, "A.1");
        assert_eq!(o.state, "In Work");
        assert_eq!(o.created_by.as_deref(), Some("Sam Lee"));
        assert_eq!(o.properties()["wc_revision"], "A.1");
        assert!(parse_object(ObjectKind::Part, &json!({ "Name": "x" })).is_none());
    }
}
