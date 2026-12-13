//! A stand-in Windchill for demos and tests. NOT for production.
//!
//! It answers the few Windchill REST Services (OData) requests the app makes,
//! in the shape PTC documents: `ProdMgmt/Parts`, `DocMgmt/Documents` and
//! `ChangeMgmt/ChangeNotices` with `$filter` (`Number eq`, `startswith(Number,..)`,
//! `contains(Name,..)`, `State/Value eq`, joined by `or` or by `and`), `$top`
//! and `$skip`, single objects by key, and
//! `ResultedByChangeObjects`. It checks HTTP basic credentials like a real
//! server would.
//!
//! For the demo it also serves a small "Windchill page" at `/Windchill/app/`
//! (the app's deep links land there) with buttons that change an object the
//! way Windchill would: new revision (with a change notice), check in a new
//! iteration, or move it to the next lifecycle state. Those buttons are the
//! stand-in's own, unauthenticated, and exist only to show the sync working.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use base64::Engine;
use chrono::{DateTime, Duration, Utc};
use serde_json::{json, Value};

use super::ObjectKind;

#[derive(Debug, Clone)]
pub struct MockObject {
    pub kind: ObjectKind,
    /// Numeric part of the object reference; a new one per iteration
    pub oid: u64,
    pub number: String,
    pub name: String,
    pub revision: String,
    pub iteration: u32,
    /// (internal value, display name)
    pub state: (String, String),
    pub created_by: String,
    pub modified_by: String,
    pub created_on: DateTime<Utc>,
    pub last_modified: DateTime<Utc>,
    /// Earlier revisions' last iterations, still returned by queries as real
    /// Windchill does: (oid, revision, iteration, state display, modified)
    pub older: Vec<(u64, String, u32, String, DateTime<Utc>)>,
    /// Change notices only: numbers of the objects they changed
    pub resulting: Vec<String>,
}

impl MockObject {
    fn class(&self) -> &'static str {
        match self.kind {
            ObjectKind::Part => "wt.part.WTPart",
            ObjectKind::Document => "wt.doc.WTDocument",
            ObjectKind::ChangeNotice => "wt.change2.WTChangeOrder2",
        }
    }

    pub fn object_id(&self) -> String {
        format!("OR:{}:{}", self.class(), self.oid)
    }

    fn odata_type(&self) -> &'static str {
        match self.kind {
            ObjectKind::Part => "#PTC.ProdMgmt.Part",
            ObjectKind::Document => "#PTC.DocMgmt.Document",
            ObjectKind::ChangeNotice => "#PTC.ChangeMgmt.ChangeNotice",
        }
    }

    fn entity(
        &self,
        oid: u64,
        revision: &str,
        iteration: u32,
        state: (&str, &str),
        modified: DateTime<Utc>,
    ) -> Value {
        json!({
            "@odata.type": self.odata_type(),
            "ID": format!("OR:{}:{}", self.class(), oid),
            "Number": self.number,
            "Name": self.name,
            "Revision": revision,
            "Version": format!("{}.{} (Design)", revision, iteration),
            "State": { "Value": state.0, "Display": state.1 },
            "CreatedBy": self.created_by,
            "ModifiedBy": self.modified_by,
            "CreatedOn": self.created_on.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            "LastModified": modified.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        })
    }

    /// Every version Windchill would return: the latest, then older revisions.
    fn entities(&self) -> Vec<Value> {
        let mut out = vec![self.entity(
            self.oid,
            &self.revision,
            self.iteration,
            (&self.state.0, &self.state.1),
            self.last_modified,
        )];
        for (oid, rev, it, state, modified) in &self.older {
            out.push(self.entity(*oid, rev, *it, ("RELEASED", state), *modified));
        }
        out
    }
}

struct Store {
    objects: Vec<MockObject>,
    next_oid: u64,
    next_cn: u32,
}

#[derive(Clone)]
pub struct MockWindchill {
    store: Arc<Mutex<Store>>,
    username: String,
    password: String,
}

impl MockWindchill {
    /// The demo product's Windchill data, readable with these credentials.
    pub fn new(username: &str, password: &str) -> Self {
        Self::with_objects(username, password, demo_dataset(Utc::now()))
    }

    pub fn with_objects(username: &str, password: &str, objects: Vec<MockObject>) -> Self {
        let next_oid = objects.iter().map(|o| o.oid).max().unwrap_or(600_000) + 8;
        let next_cn = objects
            .iter()
            .filter(|o| o.kind == ObjectKind::ChangeNotice)
            .count() as u32
            + 1;
        MockWindchill {
            store: Arc::new(Mutex::new(Store {
                objects,
                next_oid,
                next_cn,
            })),
            username: username.to_string(),
            password: password.to_string(),
        }
    }

    pub fn router(&self) -> Router {
        Router::new()
            .route("/health", get(|| async { "ok" }))
            .route("/Windchill/servlet/odata/{*rest}", get(odata))
            .route("/Windchill/app/", get(page))
            .route("/Windchill/app/mock.js", get(script))
            .route("/Windchill/mock/api/objects", get(list_objects))
            .route("/Windchill/mock/api/objects/{action}", post(change_object))
            .with_state(self.clone())
    }

    /// Changes an object as the demo page's buttons do: `revise`, `iterate`
    /// or `state`. Returns false if there is no such object.
    pub fn change(&self, number: &str, action: &str) -> bool {
        let mut store = self.store.lock().expect("mock store");
        apply(&mut store, number, action, Utc::now())
    }

    /// Removes an object, as if it were deleted in Windchill.
    pub fn remove(&self, number: &str) {
        let mut store = self.store.lock().expect("mock store");
        store.objects.retain(|o| o.number != number);
    }

    fn authorized(&self, headers: &HeaderMap) -> bool {
        let Some(value) = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
        else {
            return false;
        };
        let Some(encoded) = value.strip_prefix("Basic ") else {
            return false;
        };
        let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(encoded.trim()) else {
            return false;
        };
        decoded == format!("{}:{}", self.username, self.password).as_bytes()
    }
}

fn next_letter(rev: &str) -> String {
    crate::routes::items::next_revision(rev)
}

fn apply(store: &mut Store, number: &str, action: &str, now: DateTime<Utc>) -> bool {
    let oid = store.next_oid;
    let Some(index) = store.objects.iter().position(|o| o.number == number) else {
        return false;
    };
    match action {
        "revise" => {
            store.next_oid += 8;
            let cn_number = format!("CN-{:05}", 24100 + store.next_cn);
            store.next_cn += 1;
            let obj = &mut store.objects[index];
            let old = (
                obj.oid,
                obj.revision.clone(),
                obj.iteration,
                obj.state.1.clone(),
                obj.last_modified,
            );
            obj.older.insert(0, old);
            obj.oid = oid;
            obj.revision = next_letter(&obj.revision);
            obj.iteration = 1;
            obj.state = ("INWORK".into(), "In Work".into());
            obj.modified_by = "Morgan Reid".into();
            obj.last_modified = now;
            let name = format!("Update {} to Rev {}", obj.name, obj.revision);
            let kind = obj.kind;
            if kind != ObjectKind::ChangeNotice {
                let cn_oid = store.next_oid;
                store.next_oid += 8;
                store.objects.push(MockObject {
                    kind: ObjectKind::ChangeNotice,
                    oid: cn_oid,
                    number: cn_number,
                    name,
                    revision: "A".into(),
                    iteration: 1,
                    state: ("IMPLEMENTATION".into(), "Implementation".into()),
                    created_by: "Morgan Reid".into(),
                    modified_by: "Morgan Reid".into(),
                    created_on: now,
                    last_modified: now,
                    older: vec![],
                    resulting: vec![number.to_string()],
                });
            }
        }
        "iterate" => {
            store.next_oid += 8;
            let obj = &mut store.objects[index];
            obj.oid = oid;
            obj.iteration += 1;
            obj.modified_by = "Morgan Reid".into();
            obj.last_modified = now;
        }
        "state" => {
            let obj = &mut store.objects[index];
            obj.state = match obj.state.0.as_str() {
                "INWORK" => ("UNDERREVIEW".into(), "Under Review".into()),
                "UNDERREVIEW" => ("RELEASED".into(), "Released".into()),
                "IMPLEMENTATION" => ("RESOLVED".into(), "Resolved".into()),
                "RESOLVED" => ("IMPLEMENTATION".into(), "Implementation".into()),
                _ => ("INWORK".into(), "In Work".into()),
            };
            obj.last_modified = now;
        }
        _ => return false,
    }
    true
}

// ------------------------------------------------------------------- OData

#[derive(Debug, PartialEq)]
enum Term {
    Eq(String, String),
    StartsWith(String, String),
    Contains(String, String),
}

/// How a filter's terms combine (the app never mixes `and` with `or`).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Join {
    Any,
    All,
}

/// Parses the `$filter` forms the app sends; anything else is a 400, as a
/// real OData service would answer an expression it can't evaluate.
fn parse_filter(filter: &str) -> Option<(Vec<Term>, Join)> {
    let mut terms = Vec::new();
    let mut join: Option<Join> = None;
    let mut rest = filter.trim();
    loop {
        let (term, after) = parse_term(rest)?;
        terms.push(term);
        let after = after.trim_start();
        if after.is_empty() {
            return Some((terms, join.unwrap_or(Join::Any)));
        }
        let (this, next) = if let Some(n) = after.strip_prefix("or ") {
            (Join::Any, n)
        } else {
            (Join::All, after.strip_prefix("and ")?)
        };
        if join.is_some_and(|j| j != this) {
            return None;
        }
        join = Some(this);
        rest = next;
    }
}

/// A quoted OData string at the start of `s`: (value, the rest after it).
fn literal(s: &str) -> Option<(String, &str)> {
    let s = s.strip_prefix('\'')?;
    let mut out = String::new();
    let mut chars = s.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if c == '\'' {
            if let Some((_, '\'')) = chars.peek() {
                chars.next();
                out.push('\'');
            } else {
                return Some((out, &s[i + 1..]));
            }
        } else {
            out.push(c);
        }
    }
    None
}

fn parse_term(s: &str) -> Option<(Term, &str)> {
    for (func, make) in [
        (
            "startswith(",
            Term::StartsWith as fn(String, String) -> Term,
        ),
        ("contains(", Term::Contains as fn(String, String) -> Term),
    ] {
        if let Some(inner) = s.strip_prefix(func) {
            let (prop, after) = inner.split_once(',')?;
            let (value, after) = literal(after.trim_start())?;
            let after = after.trim_start().strip_prefix(')')?;
            return Some((make(prop.trim().to_string(), value), after));
        }
    }
    let (prop, after) = s.split_once(" eq ")?;
    let (value, after) = literal(after.trim_start())?;
    Some((Term::Eq(prop.trim().to_string(), value), after))
}

fn matches(entity: &Value, (terms, join): &(Vec<Term>, Join)) -> bool {
    // `State/Value` reads a property of a complex value
    let prop = |name: &str| {
        name.split('/')
            .try_fold(entity, |v, part| v.get(part))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let test = |t: &Term| match t {
        Term::Eq(p, v) => prop(p) == *v,
        Term::StartsWith(p, v) => prop(p).to_lowercase().starts_with(&v.to_lowercase()),
        Term::Contains(p, v) => prop(p).to_lowercase().contains(&v.to_lowercase()),
    };
    match join {
        Join::Any => terms.iter().any(test),
        Join::All => terms.iter().all(test),
    }
}

fn odata_error(status: StatusCode, message: &str) -> Response {
    (
        status,
        Json(json!({ "error": { "code": status.as_u16().to_string(), "message": message } })),
    )
        .into_response()
}

async fn odata(
    State(mock): State<MockWindchill>,
    Path(rest): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    if !mock.authorized(&headers) {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Basic realm=\"Windchill\"")],
            "Unauthorized",
        )
            .into_response();
    }
    let kinds = [
        ("ProdMgmt/Parts", ObjectKind::Part),
        ("DocMgmt/Documents", ObjectKind::Document),
        ("ChangeMgmt/ChangeNotices", ObjectKind::ChangeNotice),
    ];
    let Some((set, kind)) = kinds.iter().find(|(set, _)| rest.starts_with(set)) else {
        return odata_error(StatusCode::NOT_FOUND, "Unknown entity set");
    };
    let tail = &rest[set.len()..];
    let store = mock.store.lock().expect("mock store");

    if tail.is_empty() {
        let terms = match query.get("$filter") {
            Some(f) => match parse_filter(f) {
                Some(t) => Some(t),
                None => return odata_error(StatusCode::BAD_REQUEST, "Unsupported $filter"),
            },
            None => None,
        };
        let top = query
            .get("$top")
            .and_then(|t| t.parse::<usize>().ok())
            .unwrap_or(usize::MAX);
        let skip = query
            .get("$skip")
            .and_then(|t| t.parse::<usize>().ok())
            .unwrap_or(0);
        let value: Vec<Value> = store
            .objects
            .iter()
            .filter(|o| o.kind == *kind)
            .flat_map(|o| o.entities())
            .filter(|e| terms.as_ref().is_none_or(|t| matches(e, t)))
            .skip(skip)
            .take(top)
            .collect();
        return Json(json!({
            "@odata.context": format!("$metadata#{}", set.rsplit('/').next().unwrap_or(set)),
            "value": value,
        }))
        .into_response();
    }

    // ('OR:...') or ('OR:...')/ResultedByChangeObjects
    let Some(key_part) = tail.strip_prefix("('") else {
        return odata_error(StatusCode::NOT_FOUND, "Unknown path");
    };
    let Some((key, nav)) = key_part.split_once("')") else {
        return odata_error(StatusCode::BAD_REQUEST, "Bad key");
    };
    let Some(object) = store
        .objects
        .iter()
        .find(|o| o.kind == *kind && o.object_id() == key)
    else {
        return odata_error(StatusCode::NOT_FOUND, "No such object");
    };
    match nav {
        "" => Json(object.entities().remove(0)).into_response(),
        "/ResultedByChangeObjects" => {
            let value: Vec<Value> = store
                .objects
                .iter()
                .filter(|o| {
                    o.kind == ObjectKind::ChangeNotice && o.resulting.contains(&object.number)
                })
                .map(|o| o.entities().remove(0))
                .collect();
            Json(json!({ "value": value })).into_response()
        }
        _ => odata_error(StatusCode::NOT_FOUND, "Unknown navigation"),
    }
}

// -------------------------------------------------------------- demo page

async fn page() -> Html<&'static str> {
    Html(PAGE)
}

async fn script() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        SCRIPT,
    )
}

async fn list_objects(State(mock): State<MockWindchill>) -> Json<Value> {
    let store = mock.store.lock().expect("mock store");
    Json(Value::Array(
        store
            .objects
            .iter()
            .map(|o| {
                json!({
                    "id": o.object_id(),
                    "kind": o.kind.key(),
                    "number": o.number,
                    "name": o.name,
                    "version": format!("{}.{}", o.revision, o.iteration),
                    "state": o.state.1,
                    "modified_by": o.modified_by,
                    "last_modified": o.last_modified,
                    "resulting": o.resulting,
                    "change_notices": store.objects.iter()
                        .filter(|c| c.resulting.contains(&o.number))
                        .map(|c| c.number.clone()).collect::<Vec<_>>(),
                })
            })
            .collect(),
    ))
}

#[derive(serde::Deserialize)]
struct ChangeInput {
    number: String,
}

async fn change_object(
    State(mock): State<MockWindchill>,
    Path(action): Path<String>,
    Json(input): Json<ChangeInput>,
) -> StatusCode {
    if mock.change(&input.number, &action) {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::NOT_FOUND
    }
}

const PAGE: &str = r##"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>Windchill stand-in (demo)</title>
<style>
body{font:14px system-ui,sans-serif;margin:0;background:#f4f5f7;color:#1d2433}
header{background:#3b4a63;color:#fff;padding:10px 20px;display:flex;gap:12px;align-items:center}
header b{font-size:16px} header span{opacity:.75;font-size:12px}
main{padding:20px;max-width:980px}
.card{background:#fff;border:1px solid #d9dde3;border-radius:6px;padding:16px;margin-bottom:16px}
table{border-collapse:collapse;width:100%} td,th{text-align:left;padding:6px 8px;border-bottom:1px solid #eceef1}
th{font-size:12px;color:#5b6475;font-weight:600}
button{background:#3b4a63;color:#fff;border:0;border-radius:4px;padding:7px 12px;cursor:pointer;margin-right:8px}
button.secondary{background:#e6e9ee;color:#1d2433}
.note{background:#fff7e0;border:1px solid #f1d58a;padding:8px 12px;border-radius:4px;font-size:12px;margin-bottom:16px}
a{color:#2457c5}
</style></head>
<body><header><b>Windchill stand-in</b><span>For demos only. Not a real Windchill server.</span></header>
<main><div class="note">This page imitates a Windchill information page so the app's links have somewhere to go.
The buttons change the object the way Windchill would, so you can watch the app's sync pick it up.</div>
<div id="root">Loading...</div></main>
<script src="/Windchill/app/mock.js"></script></body></html>"##;

const SCRIPT: &str = r##"
const root = document.getElementById('root')
const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]))
async function load() {
  const res = await fetch('/Windchill/mock/api/objects')
  const objects = await res.json()
  const oid = decodeURIComponent((location.hash.split('oid=')[1] || '').split('&')[0])
  const obj = objects.find((o) => o.id === oid)
  if (obj) return detail(obj, objects)
  list(objects)
}
function row(o) {
  return `<tr><td><a href="#ptc1/tcomp/infoPage?oid=${encodeURIComponent(o.id)}">${esc(o.number)}</a></td>
    <td>${esc(o.name)}</td><td>${esc(o.version)}</td><td>${esc(o.state)}</td></tr>`
}
function list(objects) {
  const groups = [['part','Parts'],['document','Documents'],['change_notice','Change notices']]
  root.innerHTML = groups.map(([k, title]) => `<div class="card"><h3>${title}</h3><table>
    <tr><th>Number</th><th>Name</th><th>Version</th><th>State</th></tr>
    ${objects.filter((o) => o.kind === k).map(row).join('')}</table></div>`).join('')
}
function detail(o, objects) {
  const cns = (o.change_notices || []).map((n) => {
    const c = objects.find((x) => x.number === n)
    return c ? `<a href="#ptc1/tcomp/infoPage?oid=${encodeURIComponent(c.id)}">${esc(n)}</a> ${esc(c.name)} (${esc(c.state)})` : esc(n)
  }).join('<br>') || 'None'
  const changed = (o.resulting || []).map(esc).join(', ')
  root.innerHTML = `<div class="card"><div style="font-size:12px;color:#5b6475">${esc(o.kind.replace('_',' '))}</div>
    <h2 style="margin:4px 0 12px">${esc(o.number)}, ${esc(o.name)}</h2>
    <table><tr><th>Version</th><td>${esc(o.version)}</td></tr><tr><th>State</th><td>${esc(o.state)}</td></tr>
    <tr><th>Modified by</th><td>${esc(o.modified_by)}</td></tr><tr><th>Last modified</th><td>${esc(new Date(o.last_modified).toLocaleString())}</td></tr>
    ${o.kind === 'change_notice' ? `<tr><th>Changes</th><td>${changed}</td></tr>` : `<tr><th>Change notices</th><td>${cns}</td></tr>`}</table>
    <p style="margin-top:16px">
      ${o.kind !== 'change_notice' ? '<button data-a="revise">New revision (with change notice)</button>' : ''}
      <button data-a="iterate" class="secondary">Check in new iteration</button>
      <button data-a="state" class="secondary">Next lifecycle state</button>
      <a href="#" style="margin-left:8px">All objects</a></p></div>`
  root.querySelectorAll('button').forEach((b) => b.addEventListener('click', async () => {
    await fetch('/Windchill/mock/api/objects/' + b.dataset.a, { method: 'POST',
      headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ number: o.number }) })
    const list = await (await fetch('/Windchill/mock/api/objects')).json()
    const fresh = list.find((x) => x.number === o.number)
    location.hash = 'ptc1/tcomp/infoPage?oid=' + encodeURIComponent(fresh.id)
  }))
}
window.addEventListener('hashchange', load)
load()
"##;

// ------------------------------------------------------------- demo data

/// Windchill's copy of the demo product: every seeded part (same numbers and
/// names), a drawing document per part, a few parts the app doesn't list yet,
/// and change notices for the parts already on revision B.
pub fn demo_dataset(now: DateTime<Utc>) -> Vec<MockObject> {
    let people = ["Sam Lee", "Jordan Taylor", "Morgan Reid", "Chris Park"];
    let mut objects = Vec::new();
    let mut oid = 600_000u64;
    let mut cn = 0u32;
    let mut add = |kind: ObjectKind,
                   number: String,
                   name: String,
                   revised: bool,
                   iteration: u32,
                   state: (&str, &str),
                   k: usize| {
        oid += 8;
        let created = now - Duration::days(120 - (k as i64 % 60));
        let modified = now - Duration::days(30 - (k as i64 % 25));
        let mut older = Vec::new();
        if revised {
            older.push((
                oid,
                "A".to_string(),
                3,
                "Released".to_string(),
                modified - Duration::days(40),
            ));
            oid += 8;
        }
        objects.push(MockObject {
            kind,
            oid,
            number,
            name,
            revision: if revised { "B" } else { "A" }.to_string(),
            iteration,
            state: (state.0.to_string(), state.1.to_string()),
            created_by: people[k % 2].to_string(),
            modified_by: people[k % 4].to_string(),
            created_on: created,
            last_modified: modified,
            older,
            resulting: vec![],
        });
    };

    let mut cns: Vec<(String, String, String)> = Vec::new();
    for (f, (prefix, start, _, _, names)) in crate::seed::PART_FAMILIES.iter().enumerate() {
        for (n, name) in names.iter().enumerate() {
            let k = f * 12 + n;
            let number = format!("{}-{}", prefix, start + n as u32);
            let revised = k % 5 == 0;
            let state = match k % 7 {
                3 => ("INWORK", "In Work"),
                5 => ("UNDERREVIEW", "Under Review"),
                _ => ("RELEASED", "Released"),
            };
            add(
                ObjectKind::Part,
                number.clone(),
                name.to_string(),
                revised,
                1 + (k % 3) as u32,
                state,
                k,
            );
            add(
                ObjectKind::Document,
                format!("DWG-{:04}", 1000 + k * 7),
                format!("Drawing, {}", name),
                revised,
                1 + (k % 2) as u32,
                ("RELEASED", "Released"),
                k,
            );
            if revised {
                cn += 1;
                cns.push((
                    format!("CN-{:05}", 24000 + cn),
                    format!("Update {} to Rev B", name),
                    number,
                ));
            }
        }
    }
    for (i, (number, name)) in [
        ("MTR-6001", "Motor 7.5 kW IE3"),
        ("MTR-6002", "Motor 11 kW IE3"),
        ("PMP-7001", "Centrifugal pump HX-200"),
        ("SKD-8001", "Pump skid frame HX-200"),
    ]
    .iter()
    .enumerate()
    {
        add(
            ObjectKind::Part,
            number.to_string(),
            name.to_string(),
            false,
            2,
            ("INWORK", "In Work"),
            70 + i,
        );
    }
    let mut resulting_of = HashMap::new();
    for (i, (number, name, resulting)) in cns.into_iter().enumerate() {
        resulting_of.insert(number.clone(), resulting);
        add(
            ObjectKind::ChangeNotice,
            number,
            name,
            false,
            1,
            ("RESOLVED", "Resolved"),
            100 + i,
        );
    }
    for o in objects.iter_mut() {
        if let Some(r) = resulting_of.remove(&o.number) {
            o.resulting = vec![r];
        }
    }
    objects
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_parse() {
        assert_eq!(
            parse_filter("Number eq 'BRK-1001'"),
            Some((
                vec![Term::Eq("Number".into(), "BRK-1001".into())],
                Join::Any
            ))
        );
        assert_eq!(
            parse_filter("startswith(Number,'o''b') or contains(Name,'o''b')"),
            Some((
                vec![
                    Term::StartsWith("Number".into(), "o'b".into()),
                    Term::Contains("Name".into(), "o'b".into())
                ],
                Join::Any
            ))
        );
        assert_eq!(
            parse_filter("startswith(Number,'BRK') and State/Value eq 'RELEASED'"),
            Some((
                vec![
                    Term::StartsWith("Number".into(), "BRK".into()),
                    Term::Eq("State/Value".into(), "RELEASED".into())
                ],
                Join::All
            ))
        );
        assert_eq!(
            parse_filter("Number eq 'x' and Name eq 'y' or Name eq 'z'"),
            None
        );
        assert_eq!(parse_filter("Number eq 'unterminated"), None);
    }

    #[test]
    fn dataset_matches_seed() {
        let data = demo_dataset(Utc::now());
        assert!(data
            .iter()
            .any(|o| o.number == "BRK-1001" && o.kind == ObjectKind::Part));
        assert!(data
            .iter()
            .any(|o| o.number == "DWG-1000" && o.kind == ObjectKind::Document));
        let cn = data
            .iter()
            .find(|o| o.kind == ObjectKind::ChangeNotice)
            .unwrap();
        assert_eq!(cn.resulting, vec!["BRK-1001".to_string()]);
    }
}
