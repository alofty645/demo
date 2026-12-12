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
