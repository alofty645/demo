mod common;

use axum::{
    body::Body,
    http::{Method, Request, StatusCode},
};
use common::*;
use http_body_util::BodyExt;
use plm_api::build_router;
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;

const BOUNDARY: &str = "----plmtestboundary";

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/tests/fixtures/{}",
        env!("CARGO_MANIFEST_DIR"),
        name
    ))
    .unwrap()
}

/// POST a multipart form with a `file` part and optional `options` JSON.
async fn upload_raw(
    app: &axum::Router,
    uri: &str,
    filename: &str,
    bytes: &[u8],
    options: Option<Value>,
) -> (StatusCode, Vec<u8>, String) {
    let mut body: Vec<u8> = Vec::new();
    if let Some(opts) = options {
        body.extend(
            format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"options\"\r\n\r\n{}\r\n",
                opts
            )
            .as_bytes(),
        );
    }
    body.extend(
        format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());

    let req = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(
            "Content-Type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .body(Body::from(body))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let content_type = res
        .headers()
        .get("content-type")
        .map(|v| v.to_str().unwrap().to_string())
        .unwrap_or_default();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, bytes.to_vec(), content_type)
}

async fn upload(
    app: &axum::Router,
    uri: &str,
    filename: &str,
    bytes: &[u8],
    options: Option<Value>,
) -> (StatusCode, Value) {
    let (status, body, _) = upload_raw(app, uri, filename, bytes, options).await;
    let json = serde_json::from_slice(&body).unwrap_or(Value::Null);
    (status, json)
}

async fn preview(app: &axum::Router, filename: &str, bytes: &[u8]) -> (StatusCode, Value) {
    upload(app, "/api/imports/preview", filename, bytes, None).await
}

// ---------------------------------------------------------------- parsing

#[sqlx::test(migrations = "./migrations")]
async fn test_preview_xlsx(pool: PgPool) {
    let app = build_router(pool);
    let (status, body) = preview(&app, "parts.xlsx", &fixture("simple.xlsx")).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    assert_eq!(body["headers"], json!(["Part Number", "Name", "Weight kg"]));
    assert_eq!(body["row_count"], 3);
    assert_eq!(body["sample_rows"][0], json!(["P-100", "Bolt", 0.5]));
    assert_eq!(body["guessed_types"]["Weight kg"], "number");
    assert_eq!(body["guessed_types"]["Name"], "text");
}

#[sqlx::test(migrations = "./migrations")]
async fn test_preview_csv(pool: PgPool) {
    let app = build_router(pool);
    let mut csv = String::from("Code,Status,Active\n");
    for i in 0..25 {
        let status = ["Open", "Closed", "Hold"][i % 3];
        csv.push_str(&format!("C-{i},{status},{}\n", i % 2 == 0));
    }
    let (status, body) = preview(&app, "list.csv", csv.as_bytes()).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    assert_eq!(body["row_count"], 25);
    assert_eq!(body["sample_rows"].as_array().unwrap().len(), 20);
    assert_eq!(body["guessed_types"]["Status"], "enum");
    assert_eq!(
        body["enum_options"]["Status"],
        json!(["Open", "Closed", "Hold"])
    );
    assert_eq!(body["guessed_types"]["Active"], "boolean");
    assert_eq!(body["guessed_types"]["Code"], "text");
}

#[sqlx::test(migrations = "./migrations")]
async fn test_import_numeric_text_and_formula_values(pool: PgPool) {
    let app = build_router(pool);
    let (status, body) = preview(&app, "values.xlsx", &fixture("values.xlsx")).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    // Qty is "42" as text, Total is a formula with cached value 84, Made a date
    assert_eq!(
        body["sample_rows"][0],
        json!(["A-1", "42", 84.0, "2026-03-14", true])
    );
    assert_eq!(body["guessed_types"]["Qty"], "number");

    // Numbers stored as text import into number columns
    create_table(
        &app,
        json!({ "name": "Counts", "id_mode": "user", "fields": [
            { "name": "Qty", "data_type": "number" },
            { "name": "Total", "data_type": "number" },
            { "name": "Made", "data_type": "text" }
        ]}),
    )
    .await;
    let (status, body) = upload(
        &app,
        "/api/item-types/counts/import?dry_run=false",
        "values.xlsx",
        &fixture("values.xlsx"),
        Some(json!({ "id_column": "Code", "mapping": { "Qty": "qty", "Total": "total", "Made": "made" }, "update_existing": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    assert_eq!(body["summary"]["ok"], 1, "{}", body);
    let items = get(&app, "/api/item-types/counts/items").await;
    assert_eq!(items[0]["properties"]["qty"], 42.0);
    assert_eq!(items[0]["properties"]["total"], 84.0);
    assert_eq!(items[0]["properties"]["made"], "2026-03-14");
}

#[sqlx::test(migrations = "./migrations")]
async fn test_import_dates(pool: PgPool) {
    let app = build_router(pool);
    let csv = "Code,Due\nD-1,2027-03-31\nD-2,1/4/2027\nD-3,15 Apr 2027\nD-4,next week\n";
    let (status, body) = preview(&app, "dates.csv", csv.as_bytes()).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    // One cell isn't a date, so the column reads as text
    assert_eq!(body["guessed_types"]["Due"], "text");
    let (_, body) = preview(
        &app,
        "dates.csv",
        b"Code,Due\nD-1,2027-03-31\nD-2,1/4/2027\n",
    )
    .await;
    assert_eq!(body["guessed_types"]["Due"], "date");

    create_table(
        &app,
        json!({ "name": "Jobs", "id_mode": "user", "fields": [{ "name": "Due", "data_type": "date" }] }),
    )
    .await;
    let (status, body) = upload(
        &app,
        "/api/item-types/jobs/import?dry_run=false",
        "dates.csv",
        csv.as_bytes(),
        Some(json!({ "id_column": "Code", "mapping": { "Due": "due" }, "update_existing": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    assert_eq!(body["summary"]["ok"], 3, "{}", body);
    assert_eq!(body["summary"]["error"], 1, "{}", body);
    let bad = &body["rows"].as_array().unwrap()[3];
    assert!(
        bad["errors"].to_string().contains("Must be a date"),
        "{}",
        bad
    );
    let items = get(&app, "/api/item-types/jobs/items").await;
    let mut dues: Vec<&str> = items
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["properties"]["due"].as_str().unwrap())
        .collect();
    dues.sort();
    assert_eq!(dues, ["2027-03-31", "2027-04-01", "2027-04-15"]);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_import_blank_rows_and_duplicate_headers(pool: PgPool) {
    let app = build_router(pool);
    let (status, body) = preview(&app, "blanks.xlsx", &fixture("blanks.xlsx")).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    assert_eq!(body["headers"], json!(["Code", "Name"]));
    assert_eq!(body["row_count"], 2);
    assert_eq!(body["sample_rows"][1], json!(["B-2", "Second"]));

    let (status, body) = preview(&app, "dup.xlsx", &fixture("dup_headers.xlsx")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{}", body);
    let msg = body["error"]["details"]["file"].as_str().unwrap();
    assert!(msg.contains("name"), "{}", msg);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_import_csv_bom_and_cp1252(pool: PgPool) {
    let app = build_router(pool);
    let mut bom = vec![0xEF, 0xBB, 0xBF];
    bom.extend("Name,City\nZoë,Köln\n".as_bytes());
    let (status, body) = preview(&app, "bom.csv", &bom).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    assert_eq!(body["headers"], json!(["Name", "City"]));
    assert_eq!(body["sample_rows"][0], json!(["Zoë", "Köln"]));

    // Excel's plain CSV: Windows-1252 bytes (ü = 0xFC, ° = 0xB0)
    let cp1252 = b"Name,Note\nM\xfcller,90\xb0 bend\n".to_vec();
    let (status, body) = preview(&app, "excel.csv", &cp1252).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    assert_eq!(body["sample_rows"][0], json!(["Müller", "90° bend"]));
}

#[sqlx::test(migrations = "./migrations")]
async fn test_import_row_limit(pool: PgPool) {
    let app = build_router(pool);
    let mut csv = String::from("Code\n");
    for i in 0..20_001 {
        csv.push_str(&format!("R{i}\n"));
    }
    let (status, body) = preview(&app, "big.csv", csv.as_bytes()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{}", body);
    assert_eq!(
        body["error"]["details"]["file"],
        "File has 20,001 rows; the limit is 20,000."
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn test_unsupported_extension_returns_400(pool: PgPool) {
    let app = build_router(pool);
    let (status, body) = preview(&app, "notes.txt", b"hello").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{}", body);
}

// ---------------------------------------------------------------- dry run and commit

/// Suppliers ACME "Acme Ltd" and BOLT "Bolt Co"; Parts (team IDs) with a
/// required Name, Weight 0-500, unique Serial, multi-link Suppliers and
/// single-link Main Supplier.
async fn import_fixture(pool: PgPool) -> axum::Router {
    let app = build_router(pool);
    let suppliers = create_table(
        &app,
        json!({ "name": "Suppliers", "id_mode": "user", "fields": [{ "name": "Name", "data_type": "text" }] }),
    )
    .await;
    create_record(
        &app,
        "suppliers",
        json!({ "item_code": "ACME", "properties": { "name": "Acme Ltd" } }),
    )
    .await;
    create_record(
        &app,
        "suppliers",
        json!({ "item_code": "BOLT", "properties": { "name": "Bolt Co" } }),
    )
    .await;
    create_table(
        &app,
        json!({ "name": "Parts", "id_mode": "user", "fields": [
            { "name": "Name", "data_type": "text", "is_required": true },
            { "name": "Weight", "data_type": "number", "config": { "min": 0, "max": 500 } },
            { "name": "Serial", "data_type": "text", "config": { "unique": true } },
            { "name": "Suppliers", "data_type": "record_link",
              "config": { "target_item_type_id": suppliers["id"], "allow_multiple": true } },
            { "name": "Main Supplier", "data_type": "record_link",
              "config": { "target_item_type_id": suppliers["id"] } }
        ]}),
    )
    .await;
    app
}

fn parts_options(update_existing: bool) -> Value {
    json!({
        "id_column": "Part Number",
        "mapping": {
            "Name": "name", "Weight": "weight", "Serial": "serial",
            "Suppliers": "suppliers", "Main Supplier": "main_supplier", "Notes": null
        },
        "update_existing": update_existing
    })
}

async fn run_import(app: &axum::Router, csv: &str, dry_run: bool, update_existing: bool) -> Value {
    let (status, body) = upload(
        app,
        &format!("/api/item-types/parts/import?dry_run={}", dry_run),
        "parts.csv",
        csv.as_bytes(),
        Some(parts_options(update_existing)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    body
}

fn row(body: &Value, row_number: u64) -> &Value {
    body["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["row_number"] == row_number)
        .unwrap_or_else(|| panic!("no row {} in {}", row_number, body))
}

const HEADER: &str = "Part Number,Name,Weight,Serial,Suppliers,Main Supplier,Notes\n";

#[sqlx::test(migrations = "./migrations")]
async fn test_dry_run_saves_nothing(pool: PgPool) {
    let app = import_fixture(pool).await;
    let csv = format!("{HEADER}P-1,Bolt,1,S1,ACME,ACME,x\nP-2,Nut,2,S2,,,\n");
    let body = run_import(&app, &csv, true, false).await;
    assert_eq!(body["summary"]["ok"], 2, "{}", body);
    assert!(body["batch_id"].is_string());
    let items = get(&app, "/api/item-types/parts/items").await;
    assert_eq!(items.as_array().unwrap().len(), 0);
    let audit = get(&app, "/api/activity?action=IMPORT").await;
    assert_eq!(audit["entries"].as_array().unwrap().len(), 0, "{}", audit);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_commit_saves_only_valid_rows(pool: PgPool) {
    let app = import_fixture(pool).await;
    // row 3: missing required name; row 4: weight out of range; row 5: bad number
    let csv = format!(
        "{HEADER}P-1,Bolt,1,S1,,,\nP-2,,2,S2,,,\nP-3,Pin,900,S3,,,\nP-4,Cog,heavy,S4,,,\nP-5,Gear,5,S5,,,\n"
    );
    let body = run_import(&app, &csv, false, false).await;
    assert_eq!(body["summary"]["ok"], 2, "{}", body);
    assert_eq!(body["summary"]["error"], 3, "{}", body);
    assert_eq!(row(&body, 3)["status"], "error");
    assert!(row(&body, 3)["errors"]["name"].is_string(), "{}", body);
    assert_eq!(row(&body, 4)["errors"]["weight"], "Must be at most 500");
    assert_eq!(row(&body, 5)["errors"]["weight"], "Must be a number");
    assert_eq!(row(&body, 2)["item_code"], "P-1");

    let items = get(&app, "/api/item-types/parts/items").await;
    let codes: Vec<&str> = items
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["item_code"].as_str().unwrap())
        .collect();
    assert_eq!(codes, vec!["P-1", "P-5"]);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_link_matched_by_code_and_label_case_insensitive(pool: PgPool) {
    let app = import_fixture(pool).await;
    let csv = format!("{HEADER}P-1,Bolt,1,S1,acme,  bolt co ,\n");
    let body = run_import(&app, &csv, false, false).await;
    assert_eq!(body["summary"]["ok"], 1, "{}", body);
    let items = get(&app, "/api/item-types/parts/items").await;
    assert_eq!(
        items[0]["links"]["suppliers"][0]["target_item_code"],
        "ACME"
    );
    assert_eq!(
        items[0]["links"]["main_supplier"]["target_item_code"],
        "BOLT"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn test_unmatched_link_is_row_error(pool: PgPool) {
    let app = import_fixture(pool).await;
    let csv = format!("{HEADER}P-1,Bolt,1,S1,Acme Ltd.,,\n");
    let body = run_import(&app, &csv, false, false).await;
    assert_eq!(body["summary"]["error"], 1, "{}", body);
    assert_eq!(
        row(&body, 2)["errors"]["suppliers"],
        "No Suppliers called 'Acme Ltd.'"
    );
    // Never auto-created
    let suppliers = get(&app, "/api/item-types/suppliers/items").await;
    assert_eq!(suppliers.as_array().unwrap().len(), 2);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_multi_link_cell_split(pool: PgPool) {
    let app = import_fixture(pool).await;
    let csv = format!("{HEADER}P-1,Bolt,1,S1,\"ACME, Bolt Co\",,\nP-2,Nut,1,S2,BOLT;ACME,,\n");
    let body = run_import(&app, &csv, false, false).await;
    assert_eq!(body["summary"]["ok"], 2, "{}", body);
    let items = get(&app, "/api/item-types/parts/items").await;
    let codes = |i: usize| -> Vec<String> {
        items[i]["links"]["suppliers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["target_item_code"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(codes(0), vec!["ACME", "BOLT"]);
    assert_eq!(codes(1), vec!["BOLT", "ACME"]);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_import_in_file_duplicates_flagged(pool: PgPool) {
    let app = import_fixture(pool).await;
    // Same part number twice; same unique serial twice
    let csv = format!("{HEADER}P-1,Bolt,1,S1,,,\nP-1,Bolt again,1,S9,,,\nP-2,Nut,1,S1,,,\n");
    let body = run_import(&app, &csv, false, false).await;
    assert_eq!(body["summary"]["ok"], 1, "{}", body);
    assert_eq!(body["summary"]["duplicate"], 2, "{}", body);
    assert_eq!(row(&body, 3)["status"], "duplicate");
    assert_eq!(row(&body, 3)["errors"]["item_code"], "Same ID as row 2");
    assert_eq!(row(&body, 4)["status"], "duplicate");
    assert_eq!(row(&body, 4)["errors"]["serial"], "Same value as row 2");
}

#[sqlx::test(migrations = "./migrations")]
async fn test_update_existing_off_marks_duplicate(pool: PgPool) {
    let app = import_fixture(pool).await;
    create_record(
        &app,
        "parts",
        json!({ "item_code": "P-1", "properties": { "name": "Bolt" } }),
    )
    .await;
    let csv = format!("{HEADER}P-1,Bolt v2,1,S1,,,\n");
    let body = run_import(&app, &csv, false, false).await;
    assert_eq!(body["summary"]["duplicate"], 1, "{}", body);
    assert_eq!(row(&body, 2)["errors"]["item_code"], "P-1 already exists");
    let items = get(&app, "/api/item-types/parts/items").await;
    assert_eq!(items[0]["properties"]["name"], "Bolt");
}

#[sqlx::test(migrations = "./migrations")]
async fn test_update_existing_on_updates_draft(pool: PgPool) {
    let app = import_fixture(pool).await;
    create_record(
        &app,
        "parts",
        json!({ "item_code": "P-1", "properties": { "name": "Bolt", "serial": "S1" } }),
    )
    .await;
    // Serial unchanged on the same record is not a clash; empty weight leaves it alone
    let csv = format!("{HEADER}P-1,Bolt v2,,S1,ACME,,\n");
    let body = run_import(&app, &csv, false, true).await;
    assert_eq!(body["summary"]["updated"], 1, "{}", body);
    let items = get(&app, "/api/item-types/parts/items").await;
    assert_eq!(items.as_array().unwrap().len(), 1);
    assert_eq!(items[0]["properties"]["name"], "Bolt v2");
    assert_eq!(items[0]["properties"]["serial"], "S1");
    assert_eq!(items[0]["revision"], "A");
    assert_eq!(
        items[0]["links"]["suppliers"][0]["target_item_code"],
        "ACME"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn test_update_existing_released_is_error(pool: PgPool) {
    let app = import_fixture(pool).await;
    let part = create_record(
        &app,
        "parts",
        json!({ "item_code": "P-1", "properties": { "name": "Bolt" } }),
    )
    .await;
    let (status, body) = submit_and_release(&app, id(&part)).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    let csv = format!("{HEADER}P-1,Bolt v2,1,S1,,,\n");
    let body = run_import(&app, &csv, false, true).await;
    assert_eq!(body["summary"]["error"], 1, "{}", body);
    assert_eq!(
        row(&body, 2)["errors"]["item_code"],
        "P-1 is Released; create a new revision first."
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn test_import_audit_shares_batch_id(pool: PgPool) {
    let app = import_fixture(pool.clone()).await;
    let csv = format!("{HEADER}P-1,Bolt,1,S1,ACME,,\nP-2,Nut,2,S2,,,\n");
    let body = run_import(&app, &csv, false, false).await;
    let batch = body["batch_id"].as_str().unwrap();
    let rows: Vec<(String, Option<uuid::Uuid>)> = sqlx::query_as(
        "SELECT action, import_batch_id FROM audit_logs WHERE action = 'IMPORT' ORDER BY changed_at",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(rows.len(), 2);
    for (_, b) in &rows {
        assert_eq!(b.unwrap().to_string(), batch);
    }
    // Activity can filter by the batch
    let feed = get(&app, &format!("/api/activity?batch={}", batch)).await;
    assert_eq!(feed["entries"].as_array().unwrap().len(), 2, "{}", feed);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_problems_csv_has_error_column(pool: PgPool) {
    let app = import_fixture(pool).await;
    let csv = format!("{HEADER}P-1,Bolt,1,S1,,,keep\nP-2,,1,S2,,,note\n");
    let (status, bytes, content_type) = upload_raw(
        &app,
        "/api/item-types/parts/import?dry_run=true&format=problems_csv",
        "parts.csv",
        csv.as_bytes(),
        Some(parts_options(false)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(content_type.starts_with("text/csv"), "{}", content_type);
    let text = String::from_utf8(bytes).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[0].trim_start_matches('\u{feff}'),
        "Part Number,Name,Weight,Serial,Suppliers,Main Supplier,Notes,error"
    );
    assert_eq!(lines.len(), 2, "{}", text);
    assert!(lines[1].starts_with("P-2,,1,S2,,,note,"), "{}", lines[1]);
    assert!(lines[1].contains("Name: "), "{}", lines[1]);
}

// ---------------------------------------------------------------- bulk paste

async fn bulk(app: &axum::Router, updates: Value) -> (StatusCode, Value) {
    send(
        app,
        Method::PATCH,
        "/api/item-types/parts/items/bulk",
        None,
        Some(json!({ "updates": updates })),
    )
    .await
}

#[sqlx::test(migrations = "./migrations")]
async fn test_bulk_patch_all_or_nothing(pool: PgPool) {
    let app = import_fixture(pool).await;
    let a = create_record(
        &app,
        "parts",
        json!({ "item_code": "P-1", "properties": { "name": "A" } }),
    )
    .await;
    let b = create_record(
        &app,
        "parts",
        json!({ "item_code": "P-2", "properties": { "name": "B" } }),
    )
    .await;
    let c = create_record(
        &app,
        "parts",
        json!({ "item_code": "P-3", "properties": { "name": "C" } }),
    )
    .await;
    let upd = |item: &Value, props: Value| json!({ "id": item["id"], "expected_updated_at": item["updated_at"], "properties": props });

    // One bad cell: nothing is saved, the error names row index and field
    let (status, body) = bulk(
        &app,
        json!([
            upd(&a, json!({ "weight": 5 })),
            upd(&b, json!({ "weight": 900 }))
        ]),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{}", body);
    assert_eq!(body["error"]["details"]["1.weight"], "Must be at most 500");
    assert!(get_item(&app, id(&a)).await["properties"]["weight"].is_null());

    // Two pasted rows giving the same unique value clash with each other
    let (status, body) = bulk(
        &app,
        json!([
            upd(&a, json!({ "serial": "S1" })),
            upd(&b, json!({ "serial": "S1" }))
        ]),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{}", body);
    assert_eq!(body["error"]["details"]["1.serial"], "Already used by P-1");

    // All good: saved together and returned hydrated, with audit rows
    let (status, body) = bulk(
        &app,
        json!([
            upd(&a, json!({ "weight": 5, "serial": "S1" })),
            upd(&b, json!({ "weight": 6 }))
        ]),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    assert_eq!(body.as_array().unwrap().len(), 2);
    assert_eq!(body[0]["properties"]["weight"], 5.0);
    assert_eq!(body[1]["properties"]["weight"], 6.0);
    let audit = get(&app, &format!("/api/items/{}/audit", id(&a))).await;
    assert!(audit
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["action"] == "UPDATE_FIELD" && e["field_key"] == "weight"));

    // A stale row refuses the whole paste
    let (status, body) = bulk(
        &app,
        json!([
            upd(&c, json!({ "weight": 1 })),
            upd(&a, json!({ "weight": 7 }))
        ]),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{}", body);
    assert!(get_item(&app, id(&c)).await["properties"]["weight"].is_null());

    // A locked row refuses it too
    let fresh_c = get_item(&app, id(&c)).await;
    let (s, b2) = submit_and_release(&app, id(&b)).await;
    assert_eq!(s, StatusCode::OK, "{}", b2);
    let fresh_b = get_item(&app, id(&b)).await;
    let (status, body) = bulk(
        &app,
        json!([
            upd(&fresh_c, json!({ "weight": 1 })),
            upd(&fresh_b, json!({ "weight": 2 }))
        ]),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{}", body);
    assert_eq!(body["error"]["code"], "RECORD_LOCKED");
}

#[sqlx::test(migrations = "./migrations")]
async fn test_import_accepts_files_over_the_default_body_limit(pool: PgPool) {
    let app = build_router(pool);
    // About 2 MB: over the 1 MB limit for ordinary requests, under the 10 MB import limit
    let mut csv = String::from("Code,Notes\n");
    let filler = "x".repeat(200);
    for i in 0..10_000 {
        csv.push_str(&format!("R{i},{filler}\n"));
    }
    assert!(csv.len() > plm_api::DEFAULT_BODY_LIMIT);
    let (status, body) = preview(&app, "big.csv", csv.as_bytes()).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    assert_eq!(body["row_count"], 10_000);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_auto_id_table_flags_repeated_file_ids(pool: PgPool) {
    let app = build_router(pool);
    create_table(
        &app,
        json!({ "name": "Widgets", "code_prefix": "WID", "fields": [{ "name": "Name", "data_type": "text" }] }),
    )
    .await;
    let csv = "Old ID,Name\nX-1,First\nX-1,Again\nX-2,Second\n";
    let (status, body) = upload(
        &app,
        "/api/item-types/widgets/import?dry_run=false",
        "w.csv",
        csv.as_bytes(),
        Some(json!({ "id_column": "Old ID", "mapping": { "Name": "name" }, "update_existing": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    assert_eq!(body["summary"]["ok"], 2, "{}", body);
    assert_eq!(body["summary"]["duplicate"], 1, "{}", body);
    assert_eq!(row(&body, 3)["errors"]["item_code"], "Same ID as row 2");
}

#[sqlx::test(migrations = "./migrations")]
async fn test_import_unique_clash_with_existing_record(pool: PgPool) {
    let app = import_fixture(pool).await;
    create_record(
        &app,
        "parts",
        json!({ "item_code": "P-1", "properties": { "name": "Bolt", "serial": "S1" } }),
    )
    .await;
    let csv = format!("{HEADER}P-2,Nut,1,S1,,,\nP-3,Pin,1,S3,,,\n");
    let body = run_import(&app, &csv, false, false).await;
    assert_eq!(body["summary"]["ok"], 1, "{}", body);
    assert_eq!(body["summary"]["duplicate"], 1, "{}", body);
    assert_eq!(row(&body, 2)["errors"]["serial"], "Already used by P-1");
}

// ---------------------------------------------------------------- oversized sheets

/// A 5 KB workbook whose used range claims every cell of the sheet (one value in
/// A1 and one in XFD1048576) used to make the parser allocate the whole range
/// and abort the API. It is refused straight away instead.
#[sqlx::test(migrations = "./migrations")]
async fn test_sheet_with_far_away_cell_is_refused(pool: PgPool) {
    let app = build_router(pool);
    let started = std::time::Instant::now();
    let (status, body) = preview(&app, "far.xlsx", &fixture("far_cell.xlsx")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{}", body);
    let msg = body["error"]["details"]["file"].as_str().unwrap();
    assert!(msg.contains("column 16,384"), "{msg}");
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
}

/// Data in the last row of the sheet is read without filling the rows between,
/// and keeps its true row number.
#[sqlx::test(migrations = "./migrations")]
async fn test_sheet_with_far_away_row_reads_only_used_rows(pool: PgPool) {
    let app = build_router(pool);
    let (status, body) = preview(&app, "far.xlsx", &fixture("far_row.xlsx")).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    assert_eq!(body["row_count"], 2);
    assert_eq!(body["sample_rows"][1][1], "Valve");
}

#[sqlx::test(migrations = "./migrations")]
async fn test_old_excel_formats_ask_for_xlsx(pool: PgPool) {
    let app = build_router(pool);
    let (status, body) = preview(&app, "parts.xls", b"\xD0\xCF\x11\xE0").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{}", body);
    assert!(body["error"]["message"].as_str().unwrap().contains(".xlsx"));
}

#[sqlx::test(migrations = "./migrations")]
async fn test_csv_column_limit(pool: PgPool) {
    let app = build_router(pool);
    let header: Vec<String> = (0..501).map(|i| format!("c{i}")).collect();
    let csv = format!("{}\n", header.join(","));
    let (status, body) = preview(&app, "wide.csv", csv.as_bytes()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{}", body);
    // Trailing empty cells don't count towards the limit
    let csv = format!("ID,Name{}\nP-1,Pump\n", ",".repeat(800));
    let (status, body) = preview(&app, "trailing.csv", csv.as_bytes()).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_imports_are_rate_limited(pool: PgPool) {
    use plm_api::rate_limit::RateLimits;
    let app = build_router(pool).layer(axum::Extension(RateLimits::new(0, 1)));
    let csv = b"Part Number,Name\nP-1,Bolt\n";
    let (status, body) = preview(&app, "parts.csv", csv).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    let (status, body) = preview(&app, "parts.csv", csv).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{}", body);
    assert_eq!(body["error"]["code"], "RATE_LIMITED");
}
