mod common;

use axum::{
    body::Body,
    http::{HeaderMap, Method, Request, StatusCode},
};
use common::*;
use http_body_util::BodyExt;
use plm_api::build_router;
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;

const BOUNDARY: &str = "----plmattachboundary";
const PDF: &[u8] = b"%PDF-1.4\n1 0 obj << >> endobj\ntrailer << >>\n%%EOF\n";

fn multipart(filename: &str, bytes: &[u8]) -> Vec<u8> {
    let mut body = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(bytes);
    body.extend(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    body
}

async fn upload_as(
    app: &axum::Router,
    item_id: &str,
    filename: &str,
    bytes: &[u8],
    actor: &str,
) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/items/{item_id}/attachments"))
        .header("X-Acting-As", actor)
        .header(
            "Content-Type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .body(Body::from(multipart(filename, bytes)))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn upload(
    app: &axum::Router,
    item_id: &str,
    filename: &str,
    bytes: &[u8],
) -> (StatusCode, Value) {
    upload_as(app, item_id, filename, bytes, SAM).await
}

async fn download(app: &axum::Router, attachment_id: &str) -> (StatusCode, HeaderMap, Vec<u8>) {
    let req = Request::builder()
        .uri(format!("/api/attachments/{attachment_id}/content"))
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, headers, bytes.to_vec())
}

async fn list(app: &axum::Router, item_id: &str) -> Vec<Value> {
    get(app, &format!("/api/items/{item_id}/attachments"))
        .await
        .as_array()
        .unwrap()
        .clone()
}

#[sqlx::test]
async fn upload_list_download_and_audit(pool: PgPool) {
    let app = build_router(pool.clone());
    let bolt = parts_with_bolt(&app).await;
    let bolt_id = id(&bolt).to_string();

    let (status, att) = upload(&app, &bolt_id, "Test report Rev A.pdf", PDF).await;
    assert_eq!(status, StatusCode::OK, "{att}");
    assert_eq!(att["filename"], "Test report Rev A.pdf");
    assert_eq!(att["content_type"], "application/pdf");
    assert_eq!(att["preview"], "pdf");
    assert_eq!(att["size_bytes"], PDF.len());
    assert_eq!(att["uploaded_by"], "Sam Lee");
    assert_eq!(att["sha256"].as_str().unwrap().len(), 64);

    let files = list(&app, &bolt_id).await;
    assert_eq!(files.len(), 1);

    let (status, headers, bytes) = download(&app, att["id"].as_str().unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, PDF);
    assert_eq!(headers["content-type"], "application/pdf");
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert!(headers["content-security-policy"]
        .to_str()
        .unwrap()
        .contains("sandbox"));
    assert!(headers["content-disposition"]
        .to_str()
        .unwrap()
        .starts_with("attachment;"));

    // One ATTACH audit row and one outbox event, written with the upload
    let audit = get(&app, &format!("/api/items/{bolt_id}/audit")).await;
    let attach: Vec<&Value> = audit
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["action"] == "ATTACH")
        .collect();
    assert_eq!(attach.len(), 1);
    assert_eq!(attach[0]["new_value"]["filename"], "Test report Rev A.pdf");
    assert_eq!(attach[0]["changed_by"], "Sam Lee");
    let outbox: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM outbox_events WHERE event_type = 'ATTACHMENT_ADDED'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(outbox, 1);

    // Remove it: DETACH row, gone from the list, bytes cleaned up
    let (status, _) = send(
        &app,
        Method::DELETE,
        &format!("/api/attachments/{}", att["id"].as_str().unwrap()),
        Some(SAM),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(list(&app, &bolt_id).await.is_empty());
    let blobs: i64 = sqlx::query_scalar("SELECT count(*) FROM attachment_blobs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(blobs, 0);
    let audit = get(&app, &format!("/api/items/{bolt_id}/audit")).await;
    assert!(audit
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["action"] == "DETACH" && e["old_value"]["filename"] == "Test report Rev A.pdf"));
    let (status, _, _) = download(&app, att["id"].as_str().unwrap()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn refuses_wrong_types_and_disguised_files(pool: PgPool) {
    let app = build_router(pool.clone());
    let bolt = parts_with_bolt(&app).await;
    let bolt_id = id(&bolt).to_string();

    for (name, bytes) in [
        ("page.html", &b"<html><script>alert(1)</script>"[..]),
        ("logo.svg", &b"<svg onload=alert(1)/>"[..]),
        ("tool.exe", &b"MZ\x90\x00"[..]),
        ("photo.png", &b"<html><script>alert(1)</script>"[..]),
        ("report.pdf", &b"not really a pdf"[..]),
        ("empty.pdf", &b""[..]),
    ] {
        let (status, body) = upload(&app, &bolt_id, name, bytes).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{name}: {body}");
        assert!(body["error"]["details"]["file"].is_string(), "{body}");
    }
    assert!(list(&app, &bolt_id).await.is_empty());

    // Folder parts of the name are dropped
    let (status, att) = upload(&app, &bolt_id, "..\\..\\certs/ISO 9001.pdf", PDF).await;
    assert_eq!(status, StatusCode::OK, "{att}");
    assert_eq!(att["filename"], "ISO 9001.pdf");
}

#[sqlx::test]
async fn refuses_files_over_the_limit(pool: PgPool) {
    let app = build_router(pool.clone());
    let bolt = parts_with_bolt(&app).await;
    let mut big = PDF.to_vec();
    big.resize(plm_api::attachments::MAX_ATTACHMENT_BYTES + 1, b' ');
    let (status, body) = upload(&app, id(&bolt), "huge.pdf", &big).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{body}");
    assert_eq!(body["error"]["code"], "PAYLOAD_TOO_LARGE");
}

#[sqlx::test]
async fn released_revisions_keep_their_files_and_revise_copies_them(pool: PgPool) {
    let app = build_router(pool.clone());
    let bolt = parts_with_bolt(&app).await;
    let bolt_id = id(&bolt).to_string();
    let (status, att) = upload(&app, &bolt_id, "cert.pdf", PDF).await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = submit_and_release(&app, &bolt_id).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // Released: no adding or removing
    let (status, body) = upload(&app, &bolt_id, "late.pdf", PDF).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "RECORD_LOCKED");
    let (status, body) = send(
        &app,
        Method::DELETE,
        &format!("/api/attachments/{}", att["id"].as_str().unwrap()),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "RECORD_LOCKED");

    // Rev B starts with the same file; removing it there leaves Rev A's copy
    let (status, rev_b) = post(&app, &json!(bolt_id), "revise", SAM, None).await;
    assert_eq!(status, StatusCode::OK, "{rev_b}");
    let b_id = id(&rev_b).to_string();
    let b_files = list(&app, &b_id).await;
    assert_eq!(b_files.len(), 1);
    assert_eq!(b_files[0]["filename"], "cert.pdf");
    assert_ne!(b_files[0]["id"], att["id"]);

    let (status, _) = send(
        &app,
        Method::DELETE,
        &format!("/api/attachments/{}", b_files[0]["id"].as_str().unwrap()),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(list(&app, &b_id).await.is_empty());
    let (status, _, bytes) = download(&app, att["id"].as_str().unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, PDF);
}

#[sqlx::test]
async fn same_file_is_stored_once(pool: PgPool) {
    let app = build_router(pool.clone());
    let bolt = parts_with_bolt(&app).await;
    let nut = create_item(
        &app,
        "parts",
        Some(SAM),
        json!({ "properties": { "name": "Nut" } }),
    )
    .await;
    for item in [&bolt, &nut] {
        let (status, _) = upload(&app, id(item), "ISO 9001 certificate.pdf", PDF).await;
        assert_eq!(status, StatusCode::OK);
    }
    let blobs: i64 = sqlx::query_scalar("SELECT count(*) FROM attachment_blobs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(blobs, 1);

    // Removing one keeps the bytes the other still uses
    let first = list(&app, id(&bolt)).await;
    let (status, _) = send(
        &app,
        Method::DELETE,
        &format!("/api/attachments/{}", first[0]["id"].as_str().unwrap()),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let other = list(&app, id(&nut)).await;
    let (status, _, bytes) = download(&app, other[0]["id"].as_str().unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, PDF);
}

#[sqlx::test]
async fn unknown_records_and_files_are_404(pool: PgPool) {
    let app = build_router(pool.clone());
    let missing = "00000000-0000-7000-8000-00000000abcd";
    let (status, _) = send(
        &app,
        Method::GET,
        &format!("/api/items/{missing}/attachments"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = upload(&app, missing, "a.pdf", PDF).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = download(&app, missing).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
