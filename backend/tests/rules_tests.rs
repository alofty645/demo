mod common;

use axum::http::{Method, StatusCode};
use common::*;
use plm_api::build_router;
use serde_json::json;
use sqlx::PgPool;

async fn parts_table(app: &axum::Router) -> serde_json::Value {
    create_table(
        app,
        json!({
            "name": "Parts",
            "code_prefix": "PRT",
            "fields": [
                { "name": "Name", "data_type": "text" },
                { "name": "Part Number", "data_type": "text", "config": { "unique": true } },
                { "name": "Mass", "data_type": "number", "config": { "min": 0, "max": 100 } },
                { "name": "Drawing", "data_type": "text",
                  "config": { "pattern": "DWG-\\d{4}", "pattern_hint": "Use DWG- and four digits, e.g. DWG-0042" } }
            ]
        }),
    )
    .await
}

#[sqlx::test(migrations = "./migrations")]
async fn test_unique_rejects_duplicate(pool: PgPool) {
    let app = build_router(pool);
    parts_table(&app).await;
    let first = create_record(
        &app,
        "parts",
        json!({ "properties": { "part_number": "BRK-1042" } }),
    )
    .await;

    let (status, body) = send(
        &app,
        Method::POST,
        "/api/item-types/parts/items",
        None,
        Some(json!({ "properties": { "part_number": "BRK-1042" } })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        body["error"]["details"]["part_number"],
        format!("Already used by {}", first["item_code"].as_str().unwrap())
    );

    // Editing another record onto the same value is also refused
    let second = create_record(
        &app,
        "parts",
        json!({ "properties": { "part_number": "BRK-2000" } }),
    )
    .await;
    let (status, _) = patch_item(
        &app,
        &second,
        json!({ "properties": { "part_number": "BRK-1042" } }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_unique_ignores_obsolete(pool: PgPool) {
    let app = build_router(pool.clone());
    parts_table(&app).await;
    let old = create_record(
        &app,
        "parts",
        json!({ "properties": { "part_number": "BRK-1042" } }),
    )
    .await;
    sqlx::query("UPDATE items SET lifecycle_state = 'Obsolete' WHERE id = $1::uuid")
        .bind(id(&old))
        .execute(&pool)
        .await
        .unwrap();

    create_record(
        &app,
        "parts",
        json!({ "properties": { "part_number": "BRK-1042" } }),
    )
    .await;
}

#[sqlx::test(migrations = "./migrations")]
async fn test_unique_existing_duplicate_does_not_block_other_edits(pool: PgPool) {
    let app = build_router(pool.clone());
    parts_table(&app).await;
    let a = create_record(
        &app,
        "parts",
        json!({ "properties": { "part_number": "BRK-1042" } }),
    )
    .await;
    let b = create_record(
        &app,
        "parts",
        json!({ "properties": { "part_number": "BRK-9999" } }),
    )
    .await;
    // Legacy duplicate, as if imported before the rule existed
    sqlx::query("UPDATE items SET properties = $1 WHERE id = $2::uuid")
        .bind(json!({ "part_number": "BRK-1042" }))
        .bind(id(&b))
        .execute(&pool)
        .await
        .unwrap();
    let b = get_item(&app, id(&b)).await;

    let (status, body) = patch_item(&app, &b, json!({ "properties": { "name": "Bracket" } })).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    let (status, body) = patch_item(&app, &a, json!({ "properties": { "mass": 5 } })).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_unique_concurrent_creates_one_wins(pool: PgPool) {
    let app = build_router(pool);
    parts_table(&app).await;
    let body = json!({ "properties": { "part_number": "BRK-1042" } });
    let (r1, r2) = tokio::join!(
        send(
            &app,
            Method::POST,
            "/api/item-types/parts/items",
            None,
            Some(body.clone())
        ),
        send(
            &app,
            Method::POST,
            "/api/item-types/parts/items",
            None,
            Some(body.clone())
        ),
    );
    let mut statuses = vec![r1.0, r2.0];
    statuses.sort();
    assert_eq!(
        statuses,
        vec![StatusCode::OK, StatusCode::UNPROCESSABLE_ENTITY]
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn test_number_out_of_range(pool: PgPool) {
    let app = build_router(pool);
    parts_table(&app).await;
    let (status, body) = send(
        &app,
        Method::POST,
        "/api/item-types/parts/items",
        None,
        Some(json!({ "properties": { "mass": 101 } })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["details"]["mass"], "Must be at most 100");

    let (_, body) = send(
        &app,
        Method::POST,
        "/api/item-types/parts/items",
        None,
        Some(json!({ "properties": { "mass": -1 } })),
    )
    .await;
    assert_eq!(body["error"]["details"]["mass"], "Must be at least 0");
    create_record(&app, "parts", json!({ "properties": { "mass": 100 } })).await;
}

#[sqlx::test(migrations = "./migrations")]
async fn test_pattern_mismatch_uses_hint(pool: PgPool) {
    let app = build_router(pool);
    parts_table(&app).await;
    let (status, body) = send(
        &app,
        Method::POST,
        "/api/item-types/parts/items",
        None,
        Some(json!({ "properties": { "drawing": "XDWG-00420" } })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        body["error"]["details"]["drawing"],
        "Use DWG- and four digits, e.g. DWG-0042"
    );
    create_record(
        &app,
        "parts",
        json!({ "properties": { "drawing": "DWG-0042" } }),
    )
    .await;
}

#[sqlx::test(migrations = "./migrations")]
async fn test_add_rule_over_bad_data_reports_violations(pool: PgPool) {
    let app = build_router(pool);
    create_table(
        &app,
        json!({ "name": "Parts", "code_prefix": "PRT", "fields": [{ "name": "Supplier Code", "data_type": "text" }] }),
    )
    .await;
    for code in ["S-1", "S-1", "S-2"] {
        create_record(
            &app,
            "parts",
            json!({ "properties": { "supplier_code": code } }),
        )
        .await;
    }
    let (_, table) = send(&app, Method::GET, "/api/item-types/parts", None, None).await;
    let field_id = table["fields"][0]["id"].as_str().unwrap();

    let (status, body) = send(
        &app,
        Method::PATCH,
        &format!("/api/item-types/parts/fields/{}", field_id),
        None,
        Some(json!({ "config": { "unique": true } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    assert_eq!(body["violations"], 2);
    assert_eq!(body["config"]["unique"], true);

    // New duplicates are now refused, the rule is live
    let (status, _) = send(
        &app,
        Method::POST,
        "/api/item-types/parts/items",
        None,
        Some(json!({ "properties": { "supplier_code": "S-2" } })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Adding a required column over existing records reports them too
    let (status, body) = send(
        &app,
        Method::POST,
        "/api/item-types/parts/fields",
        None,
        Some(json!({ "name": "Material", "data_type": "text", "is_required": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["violations"], 3);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_min_greater_than_max_rejected(pool: PgPool) {
    let app = build_router(pool);
    parts_table(&app).await;
    let cases = [
        json!({ "name": "Bad Range", "data_type": "number", "config": { "min": 10, "max": 1 } }),
        json!({ "name": "Bad Regex", "data_type": "text", "config": { "pattern": "(" } }),
        json!({ "name": "Wrong Type", "data_type": "boolean", "config": { "unique": true } }),
        json!({ "name": "Text Range", "data_type": "text", "config": { "min": 1 } }),
    ];
    for body in cases {
        let (status, res) = send(
            &app,
            Method::POST,
            "/api/item-types/parts/fields",
            None,
            Some(body.clone()),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{} -> {}",
            body,
            res
        );
        assert!(res["error"]["details"]["config"].is_string());
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn test_search_filters_by_type(pool: PgPool) {
    let app = build_router(pool);
    parts_table(&app).await;
    create_table(
        &app,
        json!({ "name": "Suppliers", "code_prefix": "SUP", "fields": [{ "name": "Name", "data_type": "text" }] }),
    )
    .await;
    create_record(
        &app,
        "parts",
        json!({ "properties": { "name": "Acme bracket" } }),
    )
    .await;
    create_record(
        &app,
        "suppliers",
        json!({ "properties": { "name": "Acme" } }),
    )
    .await;
    create_record(
        &app,
        "suppliers",
        json!({ "properties": { "name": "Bolt Co" } }),
    )
    .await;

    let (_, all) = send(&app, Method::GET, "/api/search?q=acme", None, None).await;
    assert_eq!(all.as_array().unwrap().len(), 2);

    let (_, scoped) = send(
        &app,
        Method::GET,
        "/api/search?q=acme&type=suppliers",
        None,
        None,
    )
    .await;
    let scoped = scoped.as_array().unwrap();
    assert_eq!(scoped.len(), 1);
    assert_eq!(scoped[0]["label"], "Acme");

    // The picker opens with an empty query and lists the table
    let (_, listed) = send(
        &app,
        Method::GET,
        "/api/search?q=&type=suppliers",
        None,
        None,
    )
    .await;
    assert_eq!(listed.as_array().unwrap().len(), 2);
    let (_, unscoped) = send(&app, Method::GET, "/api/search?q=", None, None).await;
    assert_eq!(unscoped.as_array().unwrap().len(), 0);
}
