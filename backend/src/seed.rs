//! Demo data for the executive walkthrough: one product's Suppliers, Parts,
//! Assemblies, Requirements and Tests, linked, in a mix of Draft, In Review
//! and Released, with activity from all four demo users.
//!
//! The seeder drives the API in-process, so every record, link, approval and
//! audit row goes through the same rules and transactions as a real user.
//! Parts carry a few legacy data problems (added before their column rules,
//! as with an imported spreadsheet) so the data quality dashboard has
//! something to fix on stage.

use anyhow::anyhow;
use axum::{
    body::Body,
    http::{Method, Request},
    Router,
};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;
use tracing::info;

use std::sync::Arc;

use crate::error::AppResult;
use crate::windchill::WindchillClient;

const SAM: &str = "00000000-0000-7000-8000-000000000001";
const PRIYA: &str = "00000000-0000-7000-8000-000000000002";
const ALEX: &str = "00000000-0000-7000-8000-000000000003";
const JORDAN: &str = "00000000-0000-7000-8000-000000000004";

/// Seed the demo data if the database has no tables yet. A session advisory
/// lock keeps two starting API containers from seeding twice.
/// `SEED_DEMO`: `true`/`1`/`yes` seeds the HX-200 demo into an empty database;
/// unset, empty, `false`/`0`/`no` leaves it empty. Anything else stops startup.
pub fn seed_demo_from_env() -> anyhow::Result<bool> {
    parse_seed_demo(std::env::var("SEED_DEMO").ok().as_deref())
}

fn parse_seed_demo(value: Option<&str>) -> anyhow::Result<bool> {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        None | Some("") | Some("false") | Some("0") | Some("no") => Ok(false),
        Some("true") | Some("1") | Some("yes") => Ok(true),
        Some(other) => Err(anyhow::anyhow!(
            "SEED_DEMO must be true or false, got {other:?}"
        )),
    }
}

pub async fn run_seeder(pool: &PgPool) -> AppResult<()> {
    run_seeder_with(pool, None).await
}

/// [`run_seeder`] with a Windchill connection: the demo Parts then refer to
/// their Windchill parts (when Windchill answers within about half a minute).
pub async fn run_seeder_with(
    pool: &PgPool,
    windchill: Option<Arc<WindchillClient>>,
) -> AppResult<()> {
    let mut lock = pool.acquire().await?;
    sqlx::query("SELECT pg_advisory_lock(1)")
        .execute(&mut *lock)
        .await?;
    let result = seed_if_empty(pool, windchill).await;
    sqlx::query("SELECT pg_advisory_unlock(1)")
        .execute(&mut *lock)
        .await?;
    result
}

async fn seed_if_empty(pool: &PgPool, windchill: Option<Arc<WindchillClient>>) -> AppResult<()> {
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM item_types WHERE NOT is_external")
        .fetch_one(pool)
        .await?;
    if count > 0 {
        info!("Database already seeded, skipping");
        return Ok(());
    }
    info!("Seeding database with demo data...");
    let windchill = match windchill {
        Some(wc) if wait_for_windchill(&wc).await => Some(wc),
        Some(_) => {
            tracing::warn!(
                "Windchill didn't answer; seeding the demo without Windchill references"
            );
            None
        }
        None => None,
    };
    let with_windchill = windchill.is_some();
    let api = Api(crate::build_router_with(
        pool.clone(),
        crate::auth::AuthMode::Demo,
        crate::windchill::WindchillState(windchill),
    ));
    seed(&api, with_windchill).await?;
    spread_history(pool).await?;
    info!("Demo data seeded");
    Ok(())
}

/// The stand-in Windchill starts alongside the API; give it a moment.
async fn wait_for_windchill(wc: &WindchillClient) -> bool {
    for attempt in 0..15 {
        match wc.ping().await {
            Ok(()) => return true,
            Err(e) if attempt == 14 => tracing::warn!("Windchill check failed: {e}"),
            Err(_) => tokio::time::sleep(std::time::Duration::from_secs(2)).await,
        }
    }
    false
}

struct Api(Router);

impl Api {
    async fn call(&self, method: Method, uri: &str, actor: &str, body: Value) -> AppResult<Value> {
        let req = Request::builder()
            .method(method.clone())
            .uri(uri)
            .header("X-Acting-As", actor)
            .header("Content-Type", "application/json")
            .body(Body::from(body.to_string()))
            .map_err(|e| anyhow!(e))?;
        // The router never fails as a service; errors are responses
        let Ok(res) = self.0.clone().oneshot(req).await;
        let status = res.status();
        let bytes = res
            .into_body()
            .collect()
            .await
            .map_err(|e| anyhow!(e))?
            .to_bytes();
        let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        if !status.is_success() {
            return Err(anyhow!("seed {} {} -> {}: {}", method, uri, status, value).into());
        }
        Ok(value)
    }

    /// Uploads a file to a record, as the attachments panel does.
    async fn attach(
        &self,
        item: &Value,
        actor: &str,
        filename: &str,
        bytes: &[u8],
    ) -> AppResult<()> {
        const BOUNDARY: &str = "----plmseedboundary";
        let mut body = format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\n\r\n"
        )
        .into_bytes();
        body.extend_from_slice(bytes);
        body.extend(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
        let id = item["id"].as_str().unwrap_or_default();
        let uri = format!("/api/items/{id}/attachments");
        let req = Request::builder()
            .method(Method::POST)
            .uri(&uri)
            .header("X-Acting-As", actor)
            .header(
                "Content-Type",
                format!("multipart/form-data; boundary={BOUNDARY}"),
            )
            .body(Body::from(body))
            .map_err(|e| anyhow!(e))?;
        let Ok(res) = self.0.clone().oneshot(req).await;
        if !res.status().is_success() {
            return Err(anyhow!("seed POST {} -> {}", uri, res.status()).into());
        }
        Ok(())
    }

    async fn post(&self, uri: &str, actor: &str, body: Value) -> AppResult<Value> {
        self.call(Method::POST, uri, actor, body).await
    }

    async fn table(&self, body: Value) -> AppResult<Value> {
        self.post("/api/item-types", SAM, body).await
    }

    async fn record(&self, slug: &str, actor: &str, body: Value) -> AppResult<Value> {
        self.post(&format!("/api/item-types/{}/items", slug), actor, body)
            .await
    }

    /// Submit (engineer) and approve (a different approver): Draft → Released.
    async fn release(&self, item: &Value, submitter: &str, approver: &str) -> AppResult<()> {
        let id = item["id"].as_str().unwrap_or_default();
        self.post(&format!("/api/items/{}/submit", id), submitter, json!({}))
            .await?;
        self.post(&format!("/api/items/{}/approve", id), approver, json!({}))
            .await?;
        Ok(())
    }

    async fn submit(&self, item: &Value, submitter: &str, note: &str) -> AppResult<()> {
        let id = item["id"].as_str().unwrap_or_default();
        self.post(
            &format!("/api/items/{}/submit", id),
            submitter,
            json!({ "note": note }),
        )
        .await?;
        Ok(())
    }

    /// Change a column's rules after the data is in, as a team would after import.
    async fn set_rules(&self, table: &Value, key: &str, body: Value) -> AppResult<()> {
        let field = table["fields"]
            .as_array()
            .and_then(|f| f.iter().find(|f| f["key"] == key))
            .ok_or_else(|| anyhow!("seed: no field {}", key))?;
        self.call(
            Method::PATCH,
            &format!(
                "/api/item-types/{}/fields/{}",
                table["slug"].as_str().unwrap_or_default(),
                field["id"].as_str().unwrap_or_default()
            ),
            SAM,
            body,
        )
        .await?;
        Ok(())
    }
}

/// (title, kind, config) of one seeded dashboard chart
type SeedChart = (&'static str, &'static str, Value);

fn ids(items: &[&Value]) -> Value {
    Value::Array(items.iter().map(|i| i["id"].clone()).collect())
}

/// (ID, name, country, lead time days, status)
const SUPPLIERS: [(&str, &str, &str, f64, &str); 8] = [
    ("ACME", "Acme Ltd", "United Kingdom", 21.0, "Approved"),
    ("BOLTCO", "Bolt Co", "Germany", 14.0, "Approved"),
    (
        "CASTEC",
        "Castec Foundry",
        "United Kingdom",
        56.0,
        "Approved",
    ),
    (
        "DYNAFLEX",
        "Dynaflex Seals",
        "United States",
        35.0,
        "Approved",
    ),
    ("ELM", "Elm Precision", "United Kingdom", 28.0, "Approved"),
    ("NFORGE", "Northern Forge", "Sweden", 42.0, "Probation"),
    (
        "GALVATEK",
        "Galvatek Coatings",
        "Netherlands",
        10.0,
        "Approved",
    ),
    ("HYDROFIT", "Hydro Fittings Ltd", "Italy", 30.0, "Probation"),
];

/// A part family: (ID prefix, start number, material, supplier indexes, names)
pub(crate) type PartFamily = (
    &'static str,
    u32,
    &'static str,
    [usize; 2],
    [&'static str; 12],
);

pub(crate) const PART_FAMILIES: [PartFamily; 5] = [
    (
        "BRK",
        1001,
        "Steel S355",
        [2, 5],
        [
            "Pump mounting bracket",
            "Motor bracket",
            "Pipe support bracket",
            "Valve actuator bracket",
            "Cable tray bracket",
            "Sensor bracket",
            "Panel hinge bracket",
            "Filter housing bracket",
            "Gearbox foot bracket",
            "Tank strap bracket",
            "Damper bracket",
            "Handrail bracket",
        ],
    ),
    (
        "FST",
        2001,
        "Stainless 316",
        [1, 0],
        [
            "Hex bolt M12x40",
            "Hex bolt M16x60",
            "Hex nut M12",
            "Hex nut M16",
            "Flat washer M12",
            "Spring washer M16",
            "Socket cap screw M8x25",
            "Stud M20x120",
            "U-bolt 2in",
            "Anchor bolt M24",
            "Clevis pin 12mm",
            "Split pin 4mm",
        ],
    ),
    (
        "SEA",
        3001,
        "EPDM",
        [3, 0],
        [
            "Pump shaft seal",
            "Flange gasket DN50",
            "Flange gasket DN100",
            "O-ring 45x3",
            "O-ring 80x4",
            "Hatch seal strip",
            "Valve stem packing",
            "Lip seal 60mm",
            "Cover gasket",
            "Bulkhead gland seal",
            "Filter lid seal",
            "Sight glass gasket",
        ],
    ),
    (
        "VLV",
        4001,
        "Bronze",
        [7, 2],
        [
            "Gate valve DN50",
            "Gate valve DN100",
            "Ball valve DN25",
            "Butterfly valve DN150",
            "Check valve DN80",
            "Relief valve 10 bar",
            "Globe valve DN40",
            "Needle valve 1/4in",
            "Solenoid valve 24V",
            "Strainer DN50",
            "Sea chest valve",
            "Drain cock",
        ],
    ),
    (
        "PIP",
        5001,
        "Aluminium 6082",
        [4, 6],
        [
            "Pipe spool DN50 2m",
            "Pipe spool DN100 3m",
            "Elbow 90 DN50",
            "Elbow 45 DN100",
            "Tee DN80",
            "Reducer DN100-50",
            "Flange DN50 PN16",
            "Flange DN100 PN16",
            "Coupling DN25",
            "Expansion joint DN150",
            "Pipe clamp DN50",
            "Blind flange DN80",
        ],
    ),
];

/// Parts with this index within their family have no Windchill reference
/// yet, so the demo can add one.
const NOT_IN_WINDCHILL_YET: usize = 11;

async fn seed(api: &Api, windchill: bool) -> AppResult<()> {
    // ---------------------------------------------------------------- Suppliers
    let suppliers_table = api
        .table(json!({
            "name": "Suppliers", "id_mode": "user", "icon": "users",
            "description": "Approved supplier list",
            "fields": [
                { "name": "Name", "data_type": "text", "is_required": true },
                { "name": "Country", "data_type": "text" },
                { "name": "Lead Time (days)", "data_type": "number", "config": { "min": 0, "max": 365 } },
                { "name": "Status", "data_type": "enum",
                  "config": { "options": ["Approved", "Probation", "Inactive"] } }
            ]
        }))
        .await?;
    let mut suppliers = Vec::new();
    for (i, (code, name, country, lead, status)) in SUPPLIERS.iter().enumerate() {
        let actor = if i % 2 == 0 { JORDAN } else { SAM };
        let s = api
            .record(
                "suppliers",
                actor,
                json!({ "item_code": code, "properties": {
                    "name": name, "country": country, "lead_time_days": lead, "status": status
                }}),
            )
            .await?;
        if i < 3 {
            let cert = demo_pdf(
                &format!("ISO 9001:2015 Certificate - {name}"),
                &[
                    &format!("Supplier: {name} ({code})"),
                    &format!("Country: {country}"),
                    "Scope: design and manufacture of pump and valve components",
                    "Certificate valid until 2028-06-30",
                    "Demo document generated by the PLM seed data",
                ],
            );
            api.attach(
                &s,
                actor,
                &format!("{code} ISO 9001 certificate.pdf"),
                &cert,
            )
            .await?;
        }
        if i < 7 {
            api.release(&s, actor, if i % 3 == 0 { ALEX } else { PRIYA })
                .await?;
        }
        suppliers.push(s);
    }

    // ---------------------------------------------------------------- Parts
    let parts_table = api
        .table(json!({
            "name": "Parts", "id_mode": "user", "icon": "box",
            "description": "Part master list for the HX-200 pump skid",
            "fields": [
                { "name": "Name", "data_type": "text", "is_required": true },
                { "name": "Drawing No.", "data_type": "text" },
                { "name": "Material", "data_type": "enum",
                  "config": { "options": ["Steel S355", "Stainless 316", "Aluminium 6082", "Bronze", "Nylon", "EPDM"] } },
                { "name": "Weight kg", "data_type": "number" },
                { "name": "Approved Suppliers", "data_type": "record_link",
                  "config": { "target_item_type_id": suppliers_table["id"], "allow_multiple": true } }
            ]
        }))
        .await?;

    // Windchill is the master for parts: each row refers to its Windchill part,
    // with the revision, state and latest change notice read from there
    let mut wc_parts: std::collections::HashMap<String, Value> = Default::default();
    if windchill {
        api.post(
            "/api/item-types/parts/windchill-columns",
            SAM,
            json!({ "name": "Windchill part", "type": "part",
                    "show": ["wc_revision", "state", "change_notice"] }),
        )
        .await?;
        for (prefix, start, _, _, names) in PART_FAMILIES.iter() {
            for n in 0..names.len() {
                if n == NOT_IN_WINDCHILL_YET {
                    continue;
                }
                let code = format!("{}-{}", prefix, start + n as u32);
                let hit = api
                    .post(
                        "/api/windchill/resolve",
                        SAM,
                        json!({ "type": "part", "number": code }),
                    )
                    .await?;
                wc_parts.insert(code, hit["item_id"].clone());
            }
        }
        // Analysis over Windchill data, which Windchill itself doesn't make easy
        api.post(
            "/api/item-types/windchill-parts/dashboard/charts",
            SAM,
            json!({ "title": "Windchill parts by lifecycle state", "kind": "bar",
                    "config": { "group_by": "state", "measure": "count" } }),
        )
        .await?;
    }

    let mut parts: Vec<Value> = Vec::new();
    for (f, (prefix, start, material, sup, names)) in PART_FAMILIES.iter().enumerate() {
        for (n, name) in names.iter().enumerate() {
            let k = f * 12 + n;
            let code = format!("{}-{}", prefix, start + n as u32);
            let weight = ((k * 37 % 230) as f64 + 5.0) / 10.0 * (f as f64 + 1.0);
            let mut props = json!({
                "name": name,
                "drawing_no": format!("DWG-{:04}", 1000 + k * 7),
                "material": material,
                "weight_kg": (weight * 10.0).round() / 10.0,
            });
            // Legacy problems carried over from the old spreadsheet
            match code.as_str() {
                "BRK-1005" | "FST-2009" => props["drawing_no"] = json!("DWG-1211"),
                "SEA-3004" => props["drawing_no"] = json!("dwg 77"),
                "VLV-4008" => props["drawing_no"] = json!("TBC"),
                "PIP-5010" => props["weight_kg"] = json!(650),
                "FST-2011" | "SEA-3009" => {
                    props.as_object_mut().map(|o| o.remove("material"));
                }
                _ => {}
            }
            let mut linked = vec![&suppliers[sup[0]]];
            if k % 3 != 0 {
                linked.push(&suppliers[sup[1]]);
            }
            let actor = [SAM, JORDAN, SAM, JORDAN, SAM][f];
            let mut links = json!({ "approved_suppliers": ids(&linked) });
            if let Some(wc_id) = wc_parts.get(&code) {
                links["windchill_part"] = wc_id.clone();
            }
            let part = api
                .record(
                    "parts",
                    actor,
                    json!({ "item_code": code, "properties": props, "links": links }),
                )
                .await?;
            parts.push(part);
        }
    }
    // Rules the team added once the list moved here
    api.set_rules(
        &parts_table,
        "drawing_no",
        json!({ "config": { "unique": true, "pattern": "DWG-\\d{4}",
                            "pattern_hint": "DWG- and four digits, e.g. DWG-0042" } }),
    )
    .await?;
    api.set_rules(
        &parts_table,
        "weight_kg",
        json!({ "config": { "min": 0, "max": 500 } }),
    )
    .await?;
    api.set_rules(&parts_table, "material", json!({ "is_required": true }))
        .await?;

    // Clean parts get released; the problem ones stay Draft to be fixed
    let dirty = [
        "BRK-1005", "FST-2009", "SEA-3004", "VLV-4008", "PIP-5010", "FST-2011", "SEA-3009",
    ];
    let code = |v: &Value| v["item_code"].as_str().unwrap_or_default().to_string();
    for (i, part) in parts.iter().enumerate() {
        if dirty.contains(&code(part).as_str()) {
            continue;
        }
        if i % 12 < 5 {
            let approver = if i % 2 == 0 { PRIYA } else { ALEX };
            let submitter = if i % 2 == 0 { SAM } else { JORDAN };
            api.release(part, submitter, approver).await?;
        } else if i % 12 == 6 && i < 40 {
            api.submit(part, SAM, "Ready for review after supplier check")
                .await?;
        }
    }

    // ---------------------------------------------------------------- Assemblies
    let assemblies_table = api
        .table(json!({
            "name": "Assemblies", "id_mode": "user", "icon": "layers",
            "description": "HX-200 pump skid build structure",
            "fields": [
                { "name": "Name", "data_type": "text", "is_required": true },
                { "name": "Parts", "data_type": "record_link",
                  "config": { "target_item_type_id": parts_table["id"], "allow_multiple": true } },
                { "name": "Build Stage", "data_type": "enum",
                  "config": { "options": ["Concept", "Detailed design", "Production"] } }
            ]
        }))
        .await?;
    let assembly_names = [
        "Pump skid frame",
        "Main pump unit",
        "Suction manifold",
        "Discharge manifold",
        "Valve block",
        "Seal kit",
        "Instrument panel",
        "Drain line",
        "Relief line",
        "Lifting frame",
    ];
    let mut assemblies = Vec::new();
    for (a, name) in assembly_names.iter().enumerate() {
        let members: Vec<&Value> = (0..5).map(|j| &parts[(a * 6 + j * 11) % 60]).collect();
        let stage = ["Production", "Detailed design", "Concept"][a % 3];
        let asm = api
            .record(
                "assemblies",
                if a % 2 == 0 { JORDAN } else { SAM },
                json!({ "item_code": format!("ASM-{}", 100 + a), "properties": { "name": name, "build_stage": stage },
                        "links": { "parts": ids(&members) } }),
            )
            .await?;
        if a < 3 {
            api.release(&asm, JORDAN, PRIYA).await?;
        }
        assemblies.push(asm);
    }

    // ---------------------------------------------------------------- Requirements
    let requirements_table = api
        .table(json!({
            "name": "Requirements", "id_mode": "user", "icon": "file-text",
            "description": "Customer and class requirements for the skid",
            "fields": [
                { "name": "Title", "data_type": "text", "is_required": true },
                { "name": "Category", "data_type": "enum",
                  "config": { "options": ["Safety", "Performance", "Regulatory", "Environmental"] } },
                { "name": "Assembly", "data_type": "record_link",
                  "config": { "target_item_type_id": assemblies_table["id"] } }
            ]
        }))
        .await?;
    let requirement_titles = [
        ("Skid shall withstand 2g vertical lifting load", "Safety"),
        ("Pump shall deliver 120 m3/h at 6 bar", "Performance"),
        ("All pressure parts to class rules", "Regulatory"),
        ("No leakage at 1.5x design pressure", "Safety"),
        ("Noise below 85 dB(A) at 1 m", "Environmental"),
        ("Seals rated for 25 C to 90 C", "Performance"),
        ("Relief valve set at 10 bar", "Safety"),
        ("Drain to sump without dead legs", "Environmental"),
        ("Instrument panel IP56", "Regulatory"),
        ("Valve block replaceable in 4 hours", "Performance"),
        ("Corrosion protection 15 years C5-M", "Environmental"),
        ("Fasteners to ISO 4014 / 4032", "Regulatory"),
        ("Lifting points proof tested", "Safety"),
        ("Suction manifold NPSH margin 1 m", "Performance"),
        ("Bonding and earthing of all frames", "Safety"),
    ];
    let mut requirements = Vec::new();
    for (r, (title, category)) in requirement_titles.iter().enumerate() {
        let req = api
            .record(
                "requirements",
                if r % 3 == 0 { ALEX } else { SAM },
                json!({ "item_code": format!("REQ-{:03}", r + 1),
                        "properties": { "title": title, "category": category },
                        "links": { "assembly": assemblies[r % 10]["id"] } }),
            )
            .await?;
        if r < 8 {
            api.release(&req, SAM, if r % 2 == 0 { ALEX } else { PRIYA })
                .await?;
        }
        requirements.push(req);
    }

    // ---------------------------------------------------------------- Tests
    api.table(json!({
        "name": "Tests", "id_mode": "user", "icon": "shield-alert",
        "description": "Verification of requirements",
        "fields": [
            { "name": "Title", "data_type": "text", "is_required": true },
            { "name": "Method", "data_type": "enum",
              "config": { "options": ["Inspection", "Analysis", "Demonstration", "Test"] } },
            { "name": "Result", "data_type": "enum",
              "config": { "options": ["Not run", "Pass", "Fail"] } },
            { "name": "Planned Date", "data_type": "date" },
            { "name": "Hours", "data_type": "number", "config": { "min": 0 } },
            { "name": "Days to Plan", "data_type": "formula",
              "config": { "expression": "[Planned Date] - today()", "unit": "days" } },
            { "name": "Requirements", "data_type": "record_link",
              "config": { "target_item_type_id": requirements_table["id"], "allow_multiple": true } }
        ]
    }))
    .await?;
    let today = chrono::Utc::now().date_naive();
    for t in 0..20 {
        let covers: Vec<&Value> = if t % 4 == 0 {
            vec![&requirements[t % 15], &requirements[(t + 5) % 15]]
        } else {
            vec![&requirements[t % 15]]
        };
        let method = ["Test", "Inspection", "Analysis", "Demonstration"][t % 4];
        let result = if t < 9 {
            "Pass"
        } else if t == 11 {
            "Fail"
        } else {
            "Not run"
        };
        // Planned a few days apart from eight weeks ago; run tests took longer
        let planned = today - chrono::Days::new(56) + chrono::Days::new((t as u64) * 4);
        let hours = [2, 6, 3, 1][t % 4] + if result == "Fail" { 5 } else { t as i64 % 3 };
        let test = api
            .record(
                "tests",
                if t % 2 == 0 { ALEX } else { JORDAN },
                json!({ "item_code": format!("TST-{:03}", t + 1),
                        "properties": { "title": format!("{} of {}", method,
                            requirement_titles[t % 15].0.to_lowercase()), "method": method, "result": result,
                            "planned_date": crate::dates::format_date(planned), "hours": hours },
                        "links": { "requirements": ids(&covers) } }),
            )
            .await?;
        // Run tests carry their report; the first is a scan-style text log too
        if t <= 9 {
            let code = format!("TST-{:03}", t + 1);
            let title = format!(
                "{} of {}",
                method,
                requirement_titles[t % 15].0.to_lowercase()
            );
            let report = demo_pdf(
                &format!("{code} Test Report"),
                &[
                    &format!("Test: {title}"),
                    &format!("Method: {method}"),
                    &format!("Planned date: {}", crate::dates::format_date(planned)),
                    &format!(
                        "Result: {}",
                        if t == 9 {
                            "Pass (awaiting witness sign-off)"
                        } else {
                            result
                        }
                    ),
                    &format!("Hours: {hours}"),
                    "Product: HX-200 pump skid",
                    "Demo document generated by the PLM seed data",
                ],
            );
            let actor = if t % 2 == 0 { ALEX } else { JORDAN };
            api.attach(&test, actor, &format!("{code} test report.pdf"), &report)
                .await?;
            if t == 0 {
                let log = format!(
                    "time_s,flow_m3h,head_m,power_kw\n{}",
                    (0..30)
                        .map(|i| format!(
                            "{},{:.1},{:.1},{:.2}\n",
                            i * 10,
                            118.0 + (i % 5) as f64 * 0.6,
                            42.0 - (i % 4) as f64 * 0.3,
                            18.2 + (i % 3) as f64 * 0.1
                        ))
                        .collect::<String>()
                );
                api.attach(
                    &test,
                    actor,
                    &format!("{code} rig data.csv"),
                    log.as_bytes(),
                )
                .await?;
            }
        }
        if t < 6 {
            api.release(&test, JORDAN, ALEX).await?;
        } else if t == 9 {
            api.submit(&test, JORDAN, "Witnessed by class surveyor")
                .await?;
        }
    }

    // ---------------------------------------------------------------- History
    // Everything so far is last week's news: start everyone's bell from here
    for user in [SAM, PRIYA, ALEX, JORDAN] {
        api.post("/api/notifications/read-all", user, json!({}))
            .await?;
    }
    // A rejection for the approvals story
    let gate = parts
        .iter()
        .find(|p| code(p) == "VLV-4006")
        .ok_or_else(|| anyhow!("seed: no VLV-4006"))?;
    api.submit(gate, SAM, "New supplier pricing").await?;
    api.post(
        &format!(
            "/api/items/{}/reject",
            gate["id"].as_str().unwrap_or_default()
        ),
        ALEX,
        json!({ "comment": "Weight doesn't match the drawing; please check before resubmitting." }),
    )
    .await?;

    // A released part revised: assemblies still in Draft that use it get a suspect link
    let bracket = parts
        .iter()
        .find(|p| code(p) == "BRK-1003")
        .ok_or_else(|| anyhow!("seed: no BRK-1003"))?;
    let rev_b = api
        .post(
            &format!(
                "/api/items/{}/revise",
                bracket["id"].as_str().unwrap_or_default()
            ),
            JORDAN,
            json!({}),
        )
        .await?;
    // ...and changed on its new revision, so revision compare has a story:
    // stainless instead of steel, a little heavier
    let weight = rev_b["properties"]["weight_kg"].as_f64().unwrap_or(1.0);
    api.call(
        Method::PATCH,
        &format!("/api/items/{}", rev_b["id"].as_str().unwrap_or_default()),
        JORDAN,
        json!({
            "expected_updated_at": rev_b["updated_at"],
            "properties": { "material": "Stainless 316", "weight_kg": ((weight + 0.4) * 10.0).round() / 10.0 }
        }),
    )
    .await?;

    // ---------------------------------------------------------------- Groups and owners
    // Mechanical design (Sam, Jordan) owns parts and assemblies, Quality (Alex)
    // owns tests, Priya owns requirements, Jordan owns suppliers.
    let mechanical = api
        .call(
            Method::POST,
            "/api/groups",
            PRIYA,
            json!({ "name": "Mechanical design", "description": "HX-200 mechanical engineers",
                    "member_ids": [SAM, JORDAN] }),
        )
        .await?;
    let quality = api
        .call(
            Method::POST,
            "/api/groups",
            PRIYA,
            json!({ "name": "Quality", "description": "Test and inspection", "member_ids": [ALEX] }),
        )
        .await?;
    for (slug, owner) in [
        ("parts", json!({ "kind": "group", "id": mechanical["id"] })),
        (
            "assemblies",
            json!({ "kind": "group", "id": mechanical["id"] }),
        ),
        ("tests", json!({ "kind": "group", "id": quality["id"] })),
        ("requirements", json!({ "kind": "user", "id": PRIYA })),
        ("suppliers", json!({ "kind": "user", "id": JORDAN })),
    ] {
        api.call(
            Method::PUT,
            &format!("/api/item-types/{}/owner", slug),
            PRIYA,
            json!({ "owner": owner }),
        )
        .await?;
    }

    // ---------------------------------------------------------------- Approval flows
    // Assemblies need engineering review then quality sign-off; Tests need the
    // Quality group. Parts keep the default (any approver).
    api.call(
        Method::PUT,
        "/api/item-types/assemblies/approval-flow",
        PRIYA,
        json!({ "steps": [
            { "name": "Engineering review", "rule": "any", "approver_ids": [PRIYA] },
            { "name": "Quality sign-off", "rule": "any", "approver_ids": [ALEX] }
        ] }),
    )
    .await?;
    api.call(
        Method::PUT,
        "/api/item-types/tests/approval-flow",
        ALEX,
        json!({ "steps": [{ "name": "Quality sign-off", "rule": "any", "group_ids": [quality["id"]] }] }),
    )
    .await?;

    // BRK-1003 Rev B goes for approval: the reviewer sees exactly what changed
    api.submit(
        &rev_b,
        JORDAN,
        "Stainless for the corrosion requirement (REQ-011)",
    )
    .await?;

    // An assembly part-way through its two steps: Priya has reviewed it, Alex
    // (quality) is next. The first Draft assembly with no suspect links.
    for asm in assemblies[3..].iter().rev() {
        if api
            .submit(asm, SAM, "Parts list frozen for the build")
            .await
            .is_ok()
        {
            api.post(
                &format!(
                    "/api/items/{}/approve",
                    asm["id"].as_str().unwrap_or_default()
                ),
                PRIYA,
                json!({ "comment": "Parts list matches the GA drawing." }),
            )
            .await?;
            break;
        }
    }

    // ---------------------------------------------------------------- Dashboards
    let progress = json!({ "series": ["created", "submitted", "released"], "cumulative": true });
    let dashboards: [(&str, Vec<SeedChart>); 5] = [
        (
            "parts",
            vec![
                ("Parts progress over time", "line", progress.clone()),
                (
                    "Parts by lifecycle state",
                    "pie",
                    json!({ "group_by": "lifecycle_state" }),
                ),
                (
                    "Parts by material",
                    "bar",
                    json!({ "group_by": "material" }),
                ),
                (
                    "Parts by supplier country",
                    "bar",
                    json!({ "group_by": "approved_suppliers.country", "split_by": "material" }),
                ),
                (
                    "Parts by material and state",
                    "bar",
                    json!({ "group_by": "material", "split_by": "lifecycle_state" }),
                ),
                (
                    "Parts per approved supplier",
                    "bar",
                    json!({ "group_by": "approved_suppliers" }),
                ),
                (
                    "Total weight by material (kg)",
                    "bar",
                    json!({ "group_by": "material", "measure": "sum", "value_field": "weight_kg" }),
                ),
            ],
        ),
        (
            "assemblies",
            vec![
                ("Assemblies progress over time", "line", progress.clone()),
                (
                    "Assemblies by build stage",
                    "pie",
                    json!({ "group_by": "build_stage" }),
                ),
                (
                    "Assemblies by lifecycle state",
                    "bar",
                    json!({ "group_by": "lifecycle_state" }),
                ),
            ],
        ),
        (
            "requirements",
            vec![
                ("Requirements progress over time", "line", progress.clone()),
                (
                    "Requirements by category",
                    "bar",
                    json!({ "group_by": "category" }),
                ),
                (
                    "Requirements by lifecycle state",
                    "pie",
                    json!({ "group_by": "lifecycle_state" }),
                ),
            ],
        ),
        (
            "tests",
            vec![
                ("Test results", "pie", json!({ "group_by": "result" })),
                (
                    "Test hours booked",
                    "kpi",
                    json!({ "measure": "sum", "value_field": "hours" }),
                ),
                (
                    "Results by method",
                    "bar",
                    json!({ "group_by": "method", "split_by": "result" }),
                ),
                (
                    "Tests planned per week",
                    "trend",
                    json!({ "group_by": "planned_date", "step": "week", "split_by": "result", "cumulative": false }),
                ),
                (
                    "Average hours: method by result",
                    "table",
                    json!({ "group_by": "method", "split_by": "result", "measure": "avg", "value_field": "hours" }),
                ),
                (
                    "Hours against planned date",
                    "scatter",
                    json!({ "x_field": "planned_date", "y_field": "hours", "color_by": "result" }),
                ),
                (
                    "Test results by assembly",
                    "bar",
                    json!({ "group_by": "requirements.assembly", "split_by": "result" }),
                ),
                (
                    "Open tests: days to earliest plan",
                    "kpi",
                    json!({ "measure": "min", "value_field": "days_to_plan",
                            "filters": [{ "column": "result", "values": ["Not run"] }] }),
                ),
                ("Tests progress over time", "line", progress.clone()),
            ],
        ),
        (
            "suppliers",
            vec![
                (
                    "Suppliers by status",
                    "pie",
                    json!({ "group_by": "status" }),
                ),
                (
                    "Suppliers by country",
                    "bar",
                    json!({ "group_by": "country" }),
                ),
                (
                    "Average lead time by country (days)",
                    "bar",
                    json!({ "group_by": "country", "measure": "avg", "value_field": "lead_time_days" }),
                ),
            ],
        ),
    ];
    for (slug, charts) in dashboards {
        for (title, kind, config) in charts {
            api.post(
                &format!("/api/item-types/{}/dashboard/charts", slug),
                SAM,
                json!({ "title": title, "kind": kind, "config": config }),
            )
            .await?;
        }
    }

    // One shared dashboard across the tables: the programme view a manager opens
    let shared = api
        .post(
            "/api/dashboards",
            SAM,
            json!({ "name": "HX-200 programme overview",
                    "description": "Parts, tests and requirements for the pump skid on one page" }),
        )
        .await?;
    let shared_charts: [(&str, &str, &str, Value); 6] = [
        ("parts", "Parts", "kpi", json!({ "measure": "count" })),
        (
            "tests",
            "Test hours booked",
            "kpi",
            json!({ "measure": "sum", "value_field": "hours" }),
        ),
        (
            "parts",
            "Parts by lifecycle state",
            "pie",
            json!({ "group_by": "lifecycle_state" }),
        ),
        (
            "tests",
            "Test results",
            "pie",
            json!({ "group_by": "result" }),
        ),
        (
            "tests",
            "Test results by assembly",
            "bar",
            json!({ "group_by": "requirements.assembly", "split_by": "result" }),
        ),
        (
            "requirements",
            "Requirements progress over time",
            "line",
            progress.clone(),
        ),
    ];
    // Commentary for the exec reader: Priya's words, live numbers, a RAG rule
    api.post(
        &format!(
            "/api/dashboards/{}/charts",
            shared["id"].as_str().unwrap_or_default()
        ),
        PRIYA,
        json!({ "table": "parts", "title": "Programme status", "kind": "note", "config": {
            "text": "{released_pct} of parts are released and {failed} tests have failed so far ({test_hours} test hours booked). Failed tests are the main risk to the build date; retests are booked for next week.",
            "values": [
                { "name": "released_pct", "table": "parts", "measure": "percent",
                  "filters": [{ "column": "lifecycle_state", "values": ["Released"] }] },
                { "name": "failed", "table": "tests", "measure": "count",
                  "filters": [{ "column": "result", "values": ["Fail"] }] },
                { "name": "test_hours", "table": "tests", "measure": "sum", "value_field": "hours" }
            ],
            "rag_rules": [
                { "value": "failed", "operator": "gte", "threshold": 5, "color": "red" },
                { "value": "failed", "operator": "gte", "threshold": 1, "color": "amber" }
            ],
            "default_color": "green"
        } }),
    )
    .await?;
    for (table, title, kind, config) in shared_charts {
        api.post(
            &format!(
                "/api/dashboards/{}/charts",
                shared["id"].as_str().unwrap_or_default()
            ),
            SAM,
            json!({ "table": table, "title": title, "kind": kind, "config": config }),
        )
        .await?;
    }

    // Priya owns the programme view and approves changes to it; Sam has a
    // change waiting on her (design drafts work the same with approvals off)
    let shared_id = shared["id"].as_str().unwrap_or_default();
    api.call(
        Method::PUT,
        &format!("/api/dashboards/{shared_id}/owner"),
        PRIYA,
        json!({ "owner": { "kind": "user", "id": PRIYA } }),
    )
    .await?;
    api.call(
        Method::PUT,
        &format!("/api/dashboards/{shared_id}/approval-flow"),
        PRIYA,
        json!({ "steps": [{ "name": "Programme lead", "rule": "any", "approver_ids": [PRIYA] }] }),
    )
    .await?;
    let draft = api
        .post(
            &format!("/api/dashboards/{shared_id}/draft"),
            SAM,
            json!({}),
        )
        .await?;
    let draft_id = draft["id"].as_str().unwrap_or_default();
    api.post(
        &format!("/api/dashboards/{shared_id}/charts?draft={draft_id}"),
        SAM,
        json!({ "table": "parts", "title": "Parts by supplier country", "kind": "bar",
                "config": { "group_by": "approved_suppliers.country", "split_by": "lifecycle_state" } }),
    )
    .await?;
    api.post(
        &format!("/api/design-drafts/{draft_id}/submit"),
        SAM,
        json!({ "note": "Supplier spread for the sourcing review" }),
    )
    .await?;

    // A table design change that went through approval: Sam proposed a
    // column on Tests, Alex (Quality) approved it, so the design audit has a
    // row to show
    let draft = api
        .post("/api/item-types/tests/draft", SAM, json!({}))
        .await?;
    let draft_id = draft["id"].as_str().unwrap_or_default();
    api.post(
        &format!("/api/item-types/tests/fields?draft={draft_id}"),
        SAM,
        json!({ "name": "Test rig", "data_type": "enum",
                "config": { "options": ["Rig A", "Rig B", "Environmental chamber"] } }),
    )
    .await?;
    api.post(
        &format!("/api/design-drafts/{draft_id}/submit"),
        SAM,
        json!({ "note": "So we can see which rig each failure came from" }),
    )
    .await?;
    api.post(
        &format!("/api/design-drafts/{draft_id}/approve"),
        ALEX,
        json!({ "comment": "Good idea" }),
    )
    .await?;
    Ok(())
}

/// Spread the seeded history over the past days so the activity log reads
/// like a team's week rather than one second. Every row of one record moves
/// by the same amount, so its own order and edit-conflict checks still hold.
async fn spread_history(pool: &PgPool) -> AppResult<()> {
    let mut tx = pool.begin().await?;
    sqlx::query(
        r#"CREATE TEMP TABLE seed_shift ON COMMIT DROP AS
           SELECT item_type_id, item_code,
                  make_interval(mins => (row_number() OVER (ORDER BY min(created_at) DESC))::int * 90) AS shift
           FROM items GROUP BY item_type_id, item_code"#,
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        r#"UPDATE audit_logs a SET changed_at = a.changed_at - s.shift
           FROM items i JOIN seed_shift s USING (item_type_id, item_code)
           WHERE a.item_id = i.id"#,
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        r#"UPDATE attachments a SET uploaded_at = a.uploaded_at - s.shift
           FROM items i JOIN seed_shift s USING (item_type_id, item_code)
           WHERE a.item_id = i.id"#,
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        r#"UPDATE items i SET created_at = i.created_at - s.shift, updated_at = i.updated_at - s.shift
           FROM seed_shift s
           WHERE i.item_type_id = s.item_type_id AND i.item_code = s.item_code"#,
    )
    .execute(&mut *tx)
    .await?;
    // Approvals and notifications move with their record; unread notifications
    // (today's story) stay at the top of the bell
    sqlx::query(
        r#"UPDATE approval_requests r SET submitted_at = r.submitted_at - s.shift,
                                          closed_at = r.closed_at - s.shift
           FROM items i JOIN seed_shift s USING (item_type_id, item_code)
           WHERE r.item_id = i.id"#,
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        r#"UPDATE approval_decisions d SET decided_at = d.decided_at - s.shift
           FROM approval_requests r
           JOIN items i ON i.id = r.item_id
           JOIN seed_shift s USING (item_type_id, item_code)
           WHERE d.request_id = r.id"#,
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        r#"UPDATE notifications n SET created_at = n.created_at - s.shift,
                                      read_at = n.read_at - s.shift
           FROM items i JOIN seed_shift s USING (item_type_id, item_code)
           WHERE n.item_id = i.id AND n.read_at IS NOT NULL"#,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// A one-page PDF with a title and some lines of text, for demo attachments.
/// Hand-written (no PDF library): Helvetica, A4, offsets worked out for the xref.
fn demo_pdf(title: &str, lines: &[&str]) -> Vec<u8> {
    // PDF strings: escape \\, ( and ); keep to printable ASCII
    let esc = |t: &str| {
        t.chars()
            .map(|c| match c {
                '(' | ')' | '\\' => format!("\\{c}"),
                c if c.is_ascii() && !c.is_ascii_control() => c.to_string(),
                _ => "-".to_string(),
            })
            .collect::<String>()
    };
    let mut stream = format!("BT /F1 18 Tf 56 770 Td ({}) Tj ET\n", esc(title));
    stream.push_str("0.7 G 56 755 m 539 755 l S 0 G\n");
    for (i, line) in lines.iter().enumerate() {
        stream.push_str(&format!(
            "BT /F1 11 Tf 56 {} Td ({}) Tj ET\n",
            725 - (i as i32) * 20,
            esc(line)
        ));
    }
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>".to_string(),
        format!("<< /Length {} >>\nstream\n{}endstream", stream.len(), stream),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, obj) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n{}\nendobj\n", i + 1, obj).as_bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for off in offsets {
        out.extend(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
            objects.len() + 1,
            xref
        )
        .as_bytes(),
    );
    out
}

#[cfg(test)]
mod seed_flag_tests {
    use super::parse_seed_demo;

    #[test]
    fn seed_demo_values() {
        for v in [None, Some(""), Some("false"), Some("0"), Some(" No ")] {
            assert!(!parse_seed_demo(v).unwrap(), "{v:?}");
        }
        for v in [Some("true"), Some("TRUE"), Some("1"), Some("yes")] {
            assert!(parse_seed_demo(v).unwrap(), "{v:?}");
        }
        assert!(parse_seed_demo(Some("ture")).is_err());
    }
}
