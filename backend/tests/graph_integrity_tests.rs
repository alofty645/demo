use axum::{
    body::Body,
    http::{Method, Request, StatusCode},
};
use http_body_util::BodyExt;
use plm_api::build_router;
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;

async fn body_json(body: Body) -> Value {
    let bytes = body.collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

async fn setup_app(pool: PgPool) -> axum::Router {
    build_router(pool)
}

#[sqlx::test(migrations = "./migrations")]
async fn test_create_table_and_items_with_links(pool: PgPool) {
    let app = setup_app(pool).await;

    // Create parent table
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "name": "Categories",
                "code_prefix": "CAT",
                "fields": [
                    { "name": "Category Name", "data_type": "text", "is_required": true }
                ]
            })
            .to_string(),
        ))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let parent_type: Value = body_json(res.into_body()).await;
    let parent_type_id = parent_type["id"].as_str().unwrap();

    // Create parent item
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types/categories/items")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "properties": { "category_name": "Test Category" }
            })
            .to_string(),
        ))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let parent_item: Value = body_json(res.into_body()).await;
    let parent_item_id = parent_item["id"].as_str().unwrap();

    // Create child table with record_link and lookup
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "name": "Products",
                "code_prefix": "PRD",
                "fields": [
                    { "name": "Product Name", "data_type": "text", "is_required": true },
                    { "name": "Category", "data_type": "record_link", "config": { "target_item_type_id": parent_type_id } }
                ]
            })
            .to_string(),
        ))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // Add lookup field
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types/products/fields")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "name": "Category Name Lookup",
                "data_type": "lookup",
                "config": { "link_field_key": "category", "target_field_key": "category_name" }
            })
            .to_string(),
        ))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // Create child item with link
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types/products/items")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "properties": { "product_name": "Test Product" },
                "links": { "category": parent_item_id }
            })
            .to_string(),
        ))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let child_item: Value = body_json(res.into_body()).await;

    // Verify lookup is hydrated
    assert_eq!(
        child_item["lookups"]["category_name_lookup"].as_str(),
        Some("Test Category")
    );

    // Verify link is hydrated
    assert!(child_item["links"]["category"].is_object());
    assert_eq!(
        child_item["links"]["category"]["target_item_code"].as_str(),
        Some("CAT-001")
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn test_revise_marks_unpinned_links_suspect(pool: PgPool) {
    let app = setup_app(pool).await;

    // Create zone type
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "name": "Zones",
                "code_prefix": "ZN",
                "fields": [
                    { "name": "Zone Name", "data_type": "text", "is_required": true }
                ]
            })
            .to_string(),
        ))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let zone_type: Value = body_json(res.into_body()).await;

    // Create zone item
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types/zones/items")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({ "properties": { "zone_name": "Zone Alpha" } }).to_string(),
        ))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let zone: Value = body_json(res.into_body()).await;
    let zone_id = zone["id"].as_str().unwrap();

    // Release zone
    let req = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/items/{}/release", zone_id))
        .body(Body::empty())
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // Create hazard type with link to zones
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "name": "Hazards",
                "code_prefix": "HZ",
                "fields": [
                    { "name": "Hazard Name", "data_type": "text", "is_required": true },
                    { "name": "Zone", "data_type": "record_link", "config": { "target_item_type_id": zone_type["id"] } }
                ]
            })
            .to_string(),
        ))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // Create hazard linked to zone (unpinned since hazard is Draft)
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types/hazards/items")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "properties": { "hazard_name": "Test Hazard" },
                "links": { "zone": zone_id }
            })
            .to_string(),
        ))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let hazard: Value = body_json(res.into_body()).await;

    // Verify link is not suspect initially
    assert_eq!(hazard["links"]["zone"]["is_suspect"].as_bool(), Some(false));

    // Revise zone
    let req = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/items/{}/revise", zone_id))
        .body(Body::empty())
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let zone_rev_b: Value = body_json(res.into_body()).await;
    assert_eq!(zone_rev_b["revision"].as_str(), Some("B"));

    // Check that hazard's link is now suspect
    let req = Request::builder()
        .method(Method::GET)
        .uri(format!("/api/items/{}", hazard["id"].as_str().unwrap()))
        .body(Body::empty())
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let updated_hazard: Value = body_json(res.into_body()).await;

    assert_eq!(
        updated_hazard["links"]["zone"]["is_suspect"].as_bool(),
        Some(true)
    );

    // Verify audit log has MARK_SUSPECT
    let req = Request::builder()
        .method(Method::GET)
        .uri(format!("/api/items/{}/audit", hazard["id"].as_str().unwrap()))
        .body(Body::empty())
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let audit: Value = body_json(res.into_body()).await;

    let has_mark_suspect = audit
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["action"].as_str() == Some("MARK_SUSPECT"));
    assert!(has_mark_suspect);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_released_item_link_stays_pinned_on_revision(pool: PgPool) {
    let app = setup_app(pool).await;

    // Create zone type
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "name": "Zones",
                "code_prefix": "ZN",
                "fields": [
                    { "name": "Zone Name", "data_type": "text", "is_required": true }
                ]
            })
            .to_string(),
        ))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let zone_type: Value = body_json(res.into_body()).await;

    // Create and release zone
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types/zones/items")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({ "properties": { "zone_name": "Zone Alpha" } }).to_string(),
        ))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    let zone: Value = body_json(res.into_body()).await;
    let zone_id = zone["id"].as_str().unwrap();

    let req = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/items/{}/release", zone_id))
        .body(Body::empty())
        .unwrap();

    app.clone().oneshot(req).await.unwrap();

    // Create hazard type
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "name": "Hazards",
                "code_prefix": "HZ",
                "fields": [
                    { "name": "Hazard Name", "data_type": "text", "is_required": true },
                    { "name": "Zone", "data_type": "record_link", "config": { "target_item_type_id": zone_type["id"] } }
                ]
            })
            .to_string(),
        ))
        .unwrap();

    app.clone().oneshot(req).await.unwrap();

    // Create and release hazard
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types/hazards/items")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "properties": { "hazard_name": "Test Hazard" },
                "links": { "zone": zone_id }
            })
            .to_string(),
        ))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    let hazard: Value = body_json(res.into_body()).await;
    let hazard_id = hazard["id"].as_str().unwrap();

    // Release hazard (this pins the link)
    let req = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/items/{}/release", hazard_id))
        .body(Body::empty())
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let released_hazard: Value = body_json(res.into_body()).await;

    // Verify link is pinned
    assert_eq!(
        released_hazard["links"]["zone"]["pinned_target_revision"].as_str(),
        Some("A")
    );

    // Revise zone
    let req = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/items/{}/revise", zone_id))
        .body(Body::empty())
        .unwrap();

    app.clone().oneshot(req).await.unwrap();

    // Check that released hazard's link is NOT suspect (because it's pinned)
    let req = Request::builder()
        .method(Method::GET)
        .uri(format!("/api/items/{}", hazard_id))
        .body(Body::empty())
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    let hazard_after: Value = body_json(res.into_body()).await;

    assert_eq!(
        hazard_after["links"]["zone"]["is_suspect"].as_bool(),
        Some(false)
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn test_release_blocked_with_suspect_links(pool: PgPool) {
    let app = setup_app(pool).await;

    // Create zone type
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "name": "Zones",
                "code_prefix": "ZN",
                "fields": [
                    { "name": "Zone Name", "data_type": "text", "is_required": true }
                ]
            })
            .to_string(),
        ))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    let zone_type: Value = body_json(res.into_body()).await;

    // Create and release zone
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types/zones/items")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({ "properties": { "zone_name": "Zone Alpha" } }).to_string(),
        ))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    let zone: Value = body_json(res.into_body()).await;
    let zone_id = zone["id"].as_str().unwrap();

    let req = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/items/{}/release", zone_id))
        .body(Body::empty())
        .unwrap();

    app.clone().oneshot(req).await.unwrap();

    // Create hazard type with link
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "name": "Hazards",
                "code_prefix": "HZ",
                "fields": [
                    { "name": "Hazard Name", "data_type": "text", "is_required": true },
                    { "name": "Zone", "data_type": "record_link", "config": { "target_item_type_id": zone_type["id"] } }
                ]
            })
            .to_string(),
        ))
        .unwrap();

    app.clone().oneshot(req).await.unwrap();

    // Create hazard
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types/hazards/items")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "properties": { "hazard_name": "Test Hazard" },
                "links": { "zone": zone_id }
            })
            .to_string(),
        ))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    let hazard: Value = body_json(res.into_body()).await;
    let hazard_id = hazard["id"].as_str().unwrap();

    // Revise zone (makes hazard's link suspect)
    let req = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/items/{}/revise", zone_id))
        .body(Body::empty())
        .unwrap();

    app.clone().oneshot(req).await.unwrap();

    // Try to release hazard - should fail
    let req = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/items/{}/release", hazard_id))
        .body(Body::empty())
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::CONFLICT);

    // Get link ID
    let req = Request::builder()
        .method(Method::GET)
        .uri(format!("/api/items/{}", hazard_id))
        .body(Body::empty())
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    let hazard_detail: Value = body_json(res.into_body()).await;
    let link_id = hazard_detail["links"]["zone"]["link_id"].as_str().unwrap();

    // Clear suspect
    let req = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/links/{}/clear-suspect", link_id))
        .body(Body::empty())
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);

    // Now release should succeed
    let req = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/items/{}/release", hazard_id))
        .body(Body::empty())
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_patch_released_item_returns_409(pool: PgPool) {
    let app = setup_app(pool).await;

    // Create type
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "name": "Items",
                "code_prefix": "ITM",
                "fields": [
                    { "name": "Name", "data_type": "text", "is_required": true }
                ]
            })
            .to_string(),
        ))
        .unwrap();

    app.clone().oneshot(req).await.unwrap();

    // Create item
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types/items/items")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({ "properties": { "name": "Test" } }).to_string(),
        ))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    let item: Value = body_json(res.into_body()).await;
    let item_id = item["id"].as_str().unwrap();

    // Release
    let req = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/items/{}/release", item_id))
        .body(Body::empty())
        .unwrap();

    app.clone().oneshot(req).await.unwrap();

    // Try to patch
    let req = Request::builder()
        .method(Method::PATCH)
        .uri(format!("/api/items/{}", item_id))
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({ "properties": { "name": "Updated" } }).to_string(),
        ))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::CONFLICT);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_validation_bad_enum_value(pool: PgPool) {
    let app = setup_app(pool).await;

    // Create type with enum field
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "name": "Items",
                "code_prefix": "ITM",
                "fields": [
                    { "name": "Status", "data_type": "enum", "config": { "options": ["Open", "Closed"] } }
                ]
            })
            .to_string(),
        ))
        .unwrap();

    app.clone().oneshot(req).await.unwrap();

    // Try to create with invalid enum value
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types/items/items")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({ "properties": { "status": "Invalid" } }).to_string(),
        ))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_validation_wrong_unit(pool: PgPool) {
    let app = setup_app(pool).await;

    // Create type with unit_number field
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "name": "Items",
                "code_prefix": "ITM",
                "fields": [
                    { "name": "Weight", "data_type": "unit_number", "config": { "unit": "kg" } }
                ]
            })
            .to_string(),
        ))
        .unwrap();

    app.clone().oneshot(req).await.unwrap();

    // Try to create with wrong unit
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types/items/items")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({ "properties": { "weight": { "value": 100, "unit": "tonnes" } } }).to_string(),
        ))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_validation_record_link_in_properties_rejected(pool: PgPool) {
    let app = setup_app(pool).await;

    // Create parent type
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "name": "Parents",
                "code_prefix": "PAR",
                "fields": [
                    { "name": "Name", "data_type": "text" }
                ]
            })
            .to_string(),
        ))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    let parent_type: Value = body_json(res.into_body()).await;

    // Create child type with record_link
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "name": "Children",
                "code_prefix": "CHD",
                "fields": [
                    { "name": "Name", "data_type": "text" },
                    { "name": "Parent", "data_type": "record_link", "config": { "target_item_type_id": parent_type["id"] } }
                ]
            })
            .to_string(),
        ))
        .unwrap();

    app.clone().oneshot(req).await.unwrap();

    // Try to create with record_link in properties (should fail)
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types/children/items")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({ "properties": { "name": "Test", "parent": "some-uuid" } }).to_string(),
        ))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_circular_lookup_rejected(pool: PgPool) {
    let app = setup_app(pool).await;

    // Create type A
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "name": "Type A",
                "code_prefix": "TYA",
                "fields": [
                    { "name": "Value", "data_type": "text" }
                ]
            })
            .to_string(),
        ))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    let type_a: Value = body_json(res.into_body()).await;

    // Create type B with link to A
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "name": "Type B",
                "code_prefix": "TYB",
                "fields": [
                    { "name": "Link A", "data_type": "record_link", "config": { "target_item_type_id": type_a["id"] } }
                ]
            })
            .to_string(),
        ))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    let type_b: Value = body_json(res.into_body()).await;

    // Add link from A to B
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types/type-a/fields")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "name": "Link B",
                "data_type": "record_link",
                "config": { "target_item_type_id": type_b["id"] }
            })
            .to_string(),
        ))
        .unwrap();

    app.clone().oneshot(req).await.unwrap();

    // Add lookup from B to A's value
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types/type-b/fields")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "name": "Lookup A Value",
                "data_type": "lookup",
                "config": { "link_field_key": "link_a", "target_field_key": "value" }
            })
            .to_string(),
        ))
        .unwrap();

    app.clone().oneshot(req).await.unwrap();

    // Now try to add a lookup from A that would create a cycle
    // A.lookup_b_lookup -> A.link_b -> B.lookup_a_value -> B.link_a -> A.value
    // This should be rejected because B.lookup_a_value depends on A.value
    // and we're trying to make A depend on B's lookup

    // First add a lookup to A that uses link_b
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types/type-a/fields")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "name": "Lookup B Lookup",
                "data_type": "lookup",
                "config": { "link_field_key": "link_b", "target_field_key": "lookup_a_value" }
            })
            .to_string(),
        ))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    // This creates a cycle: A.lookup_b_lookup -> B.lookup_a_value -> A.value
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_delete_field_in_use_returns_409(pool: PgPool) {
    let app = setup_app(pool).await;

    // Create type with field
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "name": "Items",
                "code_prefix": "ITM",
                "fields": [
                    { "name": "Name", "data_type": "text" }
                ]
            })
            .to_string(),
        ))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    let item_type: Value = body_json(res.into_body()).await;
    let field_id = item_type["fields"][0]["id"].as_str().unwrap();

    // Create item with value
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types/items/items")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({ "properties": { "name": "Test" } }).to_string(),
        ))
        .unwrap();

    app.clone().oneshot(req).await.unwrap();

    // Try to delete field
    let req = Request::builder()
        .method(Method::DELETE)
        .uri(format!("/api/item-types/items/fields/{}", field_id))
        .body(Body::empty())
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::CONFLICT);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_delete_unused_field_succeeds(pool: PgPool) {
    let app = setup_app(pool).await;

    // Create type with field
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/item-types")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "name": "Items",
                "code_prefix": "ITM",
                "fields": [
                    { "name": "Name", "data_type": "text" },
                    { "name": "Unused", "data_type": "text" }
                ]
            })
            .to_string(),
        ))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    let item_type: Value = body_json(res.into_body()).await;
    let unused_field_id = item_type["fields"][1]["id"].as_str().unwrap();

    // Delete unused field
    let req = Request::builder()
        .method(Method::DELETE)
        .uri(format!("/api/item-types/items/fields/{}", unused_field_id))
        .body(Body::empty())
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
}
