mod common;

use axum::http::Method;
use common::*;
use plm_api::{build_router, seed::run_seeder};
use serde_json::Value;
use sqlx::PgPool;

fn table<'a>(body: &'a Value, slug: &str) -> &'a Value {
    body["tables"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["slug"] == slug)
        .unwrap_or_else(|| panic!("no table {}", slug))
}

#[sqlx::test(migrations = "./migrations")]
async fn test_seed_builds_the_demo_dataset_once(pool: PgPool) {
    run_seeder(&pool).await.unwrap();
    run_seeder(&pool).await.unwrap(); // second start: no-op

    let app = build_router(pool.clone());
    let quality = get(&app, "/api/quality").await;
    let count = |slug: &str| table(&quality, slug)["record_count"].as_i64().unwrap();
    assert_eq!(count("suppliers"), 8);
    assert_eq!(count("parts"), 60);
    assert_eq!(count("assemblies"), 10);
    assert_eq!(count("requirements"), 15);
    assert_eq!(count("tests"), 20);

    // Demo attachments: test reports (10 + one rig log) and three supplier certificates
    let files: Vec<(String, String)> = sqlx::query_as(
        "SELECT a.filename, a.preview FROM attachments a JOIN items i ON i.id = a.item_id \
         WHERE i.is_latest ORDER BY a.filename",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(files.len(), 14, "{:?}", files);
    assert!(files.contains(&("TST-001 test report.pdf".into(), "pdf".into())));
    assert!(files.contains(&("TST-001 rig data.csv".into(), "text".into())));

    // The legacy problems the demo fixes on stage
    let parts = &table(&quality, "parts")["counts"];
    assert_eq!(parts["duplicate"], 2, "{}", parts);
    assert_eq!(parts["pattern_mismatch"], 2, "{}", parts);
    assert_eq!(parts["out_of_range"], 1, "{}", parts);
    assert_eq!(parts["missing_required"], 2, "{}", parts);
    assert!(quality["overall_clean_pct"].as_f64().unwrap() > 90.0);

    // Every lifecycle state and every user shows up
    let states: Vec<String> =
        sqlx::query_scalar("SELECT DISTINCT lifecycle_state FROM items WHERE is_latest ORDER BY 1")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(states, vec!["Draft", "InReview", "Released"]);
    let users: i64 = sqlx::query_scalar("SELECT count(DISTINCT changed_by_id) FROM audit_logs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(users, 4);
    let approvals = get(&app, "/api/approvals").await;
    assert!(approvals.as_array().unwrap().len() >= 3, "{}", approvals);
    // An assembly is part-way through its two-step flow, waiting on Alex
    let assembly = approvals
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["type_slug"] == "assemblies")
        .expect("an assembly in review");
    assert_eq!(assembly["step_number"], 2, "{}", assembly);
    assert_eq!(assembly["waiting_on"], serde_json::json!(["Alex Chen"]));
    let flow = get(&app, "/api/item-types/assemblies/approval-flow").await;
    assert_eq!(flow["steps"].as_array().unwrap().len(), 2);
    // Fresh notifications for the story, the older history already read
    for (user, at_least) in [(SAM, 2), (ALEX, 2)] {
        let (_, list) = send(&app, Method::GET, "/api/notifications", Some(user), None).await;
        let unread = list["unread_count"].as_i64().unwrap();
        assert!((at_least..=8).contains(&unread), "{}: {}", user, list);
    }
    // A revised part leaves a suspect link on a Draft assembly
    let suspects: i64 = sqlx::query_scalar("SELECT count(*) FROM item_links WHERE is_suspect")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(suspects >= 1);

    // Every table opens on a ready-made dashboard whose charts all have data
    for slug in ["suppliers", "parts", "assemblies", "requirements", "tests"] {
        let dash = get(&app, &format!("/api/item-types/{}/dashboard", slug)).await;
        let charts = dash["charts"].as_array().unwrap();
        assert!(charts.len() >= 3, "{}: {}", slug, dash);
        for chart in charts {
            assert!(chart["data"]["problem"].is_null(), "{}: {}", slug, chart);
        }
    }
    // The seeded history spreads over about a week, so progress lines have shape
    let parts = get(&app, "/api/item-types/parts/dashboard").await;
    let progress = &parts["charts"][0]["data"];
    assert!(
        progress["dates"].as_array().unwrap().len() >= 5,
        "{}",
        progress
    );
}

/// The demo's import step, against the seeded data: the messy spreadsheet
/// finds 100 good rows, 16 problems and 4 duplicates, exactly as the script says.
#[sqlx::test(migrations = "./migrations")]
async fn test_messy_demo_spreadsheet_against_seed(pool: PgPool) {
    use axum::{body::Body, http::Request};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    run_seeder(&pool).await.unwrap();
    let app = build_router(pool);
    let bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../demo/messy-parts-list.xlsx"
    ))
    .unwrap();

    let preview_and_check = |uri: String, options: Option<Value>| {
        let app = app.clone();
        let bytes = bytes.clone();
        async move {
            let b = "----seedtest";
            let mut body = Vec::new();
            if let Some(o) = options {
                body.extend(
                    format!(
                        "--{b}\r\nContent-Disposition: form-data; name=\"options\"\r\n\r\n{o}\r\n"
                    )
                    .as_bytes(),
                );
            }
            body.extend(format!("--{b}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"messy-parts-list.xlsx\"\r\n\r\n").as_bytes());
            body.extend(bytes);
            body.extend(format!("\r\n--{b}--\r\n").as_bytes());
            let req = Request::builder()
                .method("POST")
                .uri(uri)
                .header("Content-Type", format!("multipart/form-data; boundary={b}"))
                .body(Body::from(body))
                .unwrap();
            let res = app.oneshot(req).await.unwrap();
            let status = res.status();
            let bytes = res.into_body().collect().await.unwrap().to_bytes();
            let json: Value = serde_json::from_slice(&bytes).unwrap();
            assert!(status.is_success(), "{}", json);
            json
        }
    };

    let preview = preview_and_check("/api/imports/preview".into(), None).await;
    assert_eq!(preview["row_count"], 120);

    // The wizard's automatic mapping: headers match the Parts columns by name
    let options = serde_json::json!({
        "id_column": "Part Number",
        "mapping": {
            "Name": "name", "Drawing No.": "drawing_no", "Material": "material",
            "Weight (kg)": "weight_kg", "Approved Suppliers": "approved_suppliers", "Notes": null
        },
        "update_existing": false
    });
    let result = preview_and_check(
        "/api/item-types/parts/import?dry_run=true".into(),
        Some(options.clone()),
    )
    .await;
    assert_eq!(result["summary"]["ok"], 100, "{}", result["summary"]);
    assert_eq!(result["summary"]["error"], 16, "{}", result["summary"]);
    assert_eq!(result["summary"]["duplicate"], 4, "{}", result["summary"]);

    // Committing it shows on the Parts dashboard as 100 more created today
    let created_today = |dash: &Value| {
        let values = dash["charts"][0]["data"]["series"][0]["values"]
            .as_array()
            .unwrap()
            .clone();
        values.last().unwrap().as_i64().unwrap()
    };
    let before = created_today(&get(&app, "/api/item-types/parts/dashboard").await);
    preview_and_check(
        "/api/item-types/parts/import?dry_run=false".into(),
        Some(options),
    )
    .await;
    let after = created_today(&get(&app, "/api/item-types/parts/dashboard").await);
    assert_eq!(after - before, 100);
}
