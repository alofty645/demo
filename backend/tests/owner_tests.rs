//! Groups, table and record owners, group approval steps and "My work".
mod common;

use axum::http::{Method, StatusCode};
use common::*;
use plm_api::build_router;
use serde_json::{json, Value};
use sqlx::PgPool;

async fn create_group(app: &axum::Router, name: &str, members: Value) -> Value {
    let (status, body) = send(
        app,
        Method::POST,
        "/api/groups",
        Some(SAM),
        Some(json!({ "name": name, "member_ids": members })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    body
}

async fn set_table_owner(app: &axum::Router, slug: &str, owner: Value) -> (StatusCode, Value) {
    send(
        app,
        Method::PUT,
        &format!("/api/item-types/{}/owner", slug),
        Some(SAM),
        Some(json!({ "owner": owner })),
    )
    .await
}

async fn set_owner(
    app: &axum::Router,
    actor: &str,
    ids: Vec<&str>,
    owner: Value,
) -> (StatusCode, Value) {
    send(
        app,
        Method::PUT,
        "/api/items/owner",
        Some(actor),
        Some(json!({ "item_ids": ids, "owner": owner })),
    )
    .await
}

fn user(id: &str) -> Value {
    json!({ "kind": "user", "id": id })
}

fn group(g: &Value) -> Value {
    json!({ "kind": "group", "id": g["id"] })
}

async fn my_work(app: &axum::Router, actor: &str) -> Value {
    let (status, body) = send(app, Method::GET, "/api/my-work", Some(actor), None).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    body
}

#[sqlx::test(migrations = "./migrations")]
async fn groups_crud_and_name_rules(pool: PgPool) {
    let app = build_router(pool);
    let g = create_group(&app, "Pump team", json!([SAM, JORDAN, SAM])).await;
    assert_eq!(g["members"].as_array().unwrap().len(), 2);

    let (status, _) = send(
        &app,
        Method::POST,
        "/api/groups",
        None,
        Some(json!({ "name": "pump TEAM" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, body) = send(
        &app,
        Method::POST,
        "/api/groups",
        None,
        Some(json!({ "name": "  " })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body["error"]["details"]["name"].is_string());
    let (status, _) = send(
        &app,
        Method::POST,
        "/api/groups",
        None,
        Some(json!({ "name": "Ghosts", "member_ids": ["00000000-0000-7000-8000-0000000000ff"] })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let (status, updated) = send(
        &app,
        Method::PATCH,
        &format!("/api/groups/{}", id(&g)),
        None,
        Some(json!({ "name": "Pump skid", "description": "Mechanical", "member_ids": [PRIYA] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", updated);
    assert_eq!(updated["name"], "Pump skid");
    assert_eq!(updated["members"][0]["name"], "Priya Shah");

    let list = get(&app, "/api/groups").await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    let (status, _) = send(
        &app,
        Method::DELETE,
        &format!("/api/groups/{}", id(&g)),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(get(&app, "/api/groups").await.as_array().unwrap().len(), 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn group_delete_refused_while_used(pool: PgPool) {
    let app = build_router(pool);
    parts_with_bolt(&app).await;
    let g = create_group(&app, "Pump team", json!([SAM])).await;
    let (status, _) = set_table_owner(&app, "parts", group(&g)).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = send(
        &app,
        Method::DELETE,
        &format!("/api/groups/{}", id(&g)),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body["error"]["message"].as_str().unwrap().contains("Parts"));
}

#[sqlx::test(migrations = "./migrations")]
async fn table_owner_inherited_and_record_override(pool: PgPool) {
    let app = build_router(pool);
    let bolt = parts_with_bolt(&app).await;
    // Nobody set: the creator
    let item = get_item(&app, id(&bolt)).await;
    assert_eq!(item["owner"]["name"], "Sam Lee");
    assert_eq!(item["owner"]["source"], "creator");

    let g = create_group(&app, "Pump team", json!([JORDAN])).await;
    let (status, body) = set_table_owner(&app, "parts", group(&g)).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    assert_eq!(body["owner"]["name"], "Pump team");
    let item = get_item(&app, id(&bolt)).await;
    assert_eq!(item["owner"]["kind"], "group");
    assert_eq!(item["owner"]["source"], "table");

    let (status, items) = set_owner(&app, SAM, vec![id(&bolt)], user(PRIYA)).await;
    assert_eq!(status, StatusCode::OK, "{}", items);
    assert_eq!(items[0]["owner"]["name"], "Priya Shah");
    assert_eq!(items[0]["owner"]["source"], "record");

    // Clearing goes back to the table's owner
    let (_, items) = set_owner(&app, SAM, vec![id(&bolt)], Value::Null).await;
    assert_eq!(items[0]["owner"]["source"], "table");

    // Two changes, two audit rows
    let audit = get(&app, &format!("/api/items/{}/audit", id(&bolt))).await;
    let set_owner_rows = audit
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["action"] == "SET_OWNER")
        .count();
    assert_eq!(set_owner_rows, 2);

    // Unknown owner
    let (status, _) = set_owner(
        &app,
        SAM,
        vec![id(&bolt)],
        user("00000000-0000-7000-8000-0000000000ff"),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test(migrations = "./migrations")]
async fn owner_change_on_released_keeps_updated_at_and_revise_keeps_owner(pool: PgPool) {
    let app = build_router(pool);
    let bolt = parts_with_bolt(&app).await;
    let (status, body) = submit_and_release(&app, id(&bolt)).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    let before = get_item(&app, id(&bolt)).await;

    let (status, items) = set_owner(&app, SAM, vec![id(&bolt)], user(JORDAN)).await;
    assert_eq!(status, StatusCode::OK, "{}", items);
    assert_eq!(items[0]["updated_at"], before["updated_at"]);
    assert_eq!(items[0]["lifecycle_state"], "Released");

    let (status, rev_b) = send(
        &app,
        Method::POST,
        &format!("/api/items/{}/revise", id(&bolt)),
        Some(SAM),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", rev_b);
    assert_eq!(rev_b["owner"]["name"], "Jordan Taylor");
    assert_eq!(rev_b["owner"]["source"], "record");
}

#[sqlx::test(migrations = "./migrations")]
async fn bulk_owner_mixed_tables_rejected(pool: PgPool) {
    let app = build_router(pool.clone());
    let bolt = parts_with_bolt(&app).await;
    create_type(
        &app,
        "Tests",
        "TST",
        json!([{ "name": "Name", "data_type": "text" }]),
    )
    .await;
    let test = create_item(
        &app,
        "tests",
        None,
        json!({ "properties": { "name": "Burst" } }),
    )
    .await;
    let (status, _) = set_owner(&app, SAM, vec![id(&bolt), id(&test)], user(PRIYA)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let item = get_item(&app, id(&bolt)).await;
    assert_eq!(item["owner"]["source"], "creator");

    // Windchill-style read-only tables refuse record owners
    sqlx::query(
        "UPDATE item_types SET is_external = true, external_source = 'windchill:part' WHERE slug = 'tests'",
    )
    .execute(&pool)
    .await
    .unwrap();
    let (status, body) = set_owner(&app, SAM, vec![id(&test)], user(PRIYA)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{}", body);
    assert_eq!(body["error"]["code"], "RECORD_LOCKED");
}

#[sqlx::test(migrations = "./migrations")]
async fn suspect_notification_goes_to_group_owner(pool: PgPool) {
    let app = build_router(pool);
    let parts = create_type(
        &app,
        "Parts",
        "PRT",
        json!([{ "name": "Name", "data_type": "text" }]),
    )
    .await;
    create_type(
        &app,
        "Assemblies",
        "ASM",
        json!([
            { "name": "Name", "data_type": "text" },
            { "name": "Part", "data_type": "record_link", "config": { "target_item_type_id": parts["id"] } }
        ]),
    )
    .await;
    let part = create_item(
        &app,
        "parts",
        None,
        json!({ "properties": { "name": "Bolt" } }),
    )
    .await;
    let asm = create_item(
        &app,
        "assemblies",
        Some(SAM),
        json!({ "properties": { "name": "Skid" }, "links": { "part": id(&part) } }),
    )
    .await;
    let g = create_group(&app, "Assembly team", json!([JORDAN, ALEX])).await;
    let (status, _) = set_owner(&app, SAM, vec![id(&asm)], group(&g)).await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = submit_and_release(&app, id(&part)).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    let (status, body) = send(
        &app,
        Method::POST,
        &format!("/api/items/{}/revise", id(&part)),
        Some(PRIYA),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", body);

    for who in [JORDAN, ALEX] {
        let (_, list) = send(&app, Method::GET, "/api/notifications", Some(who), None).await;
        assert!(
            list["notifications"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n["kind"] == "suspect"),
            "{} got no suspect notification: {}",
            who,
            list
        );
    }
    // The creator no longer gets it
    let (_, list) = send(&app, Method::GET, "/api/notifications", Some(SAM), None).await;
    assert!(!list["notifications"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n["kind"] == "suspect"));

    // Jordan's My work lists the suspect assembly
    let work = my_work(&app, JORDAN).await;
    assert_eq!(work["counts"]["suspect"], 1);
    assert_eq!(work["suspect"][0]["item_code"], asm["item_code"]);
}

#[sqlx::test(migrations = "./migrations")]
async fn group_approval_steps(pool: PgPool) {
    let app = build_router(pool);
    let bolt = parts_with_bolt(&app).await;
    let g = create_group(&app, "Mechanical", json!([JORDAN, ALEX])).await;

    // "Everyone" over a group of two is allowed
    let (status, flow) = send(
        &app,
        Method::PUT,
        "/api/item-types/parts/approval-flow",
        Some(PRIYA),
        Some(
            json!({ "steps": [{ "name": "Mech review", "rule": "all", "group_ids": [g["id"]] }] }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", flow);
    assert_eq!(flow["steps"][0]["groups"][0]["name"], "Mechanical");
    assert_eq!(flow["steps"][0]["approvers"].as_array().unwrap().len(), 2);

    let (status, body) = post(&app, &bolt["id"], "submit", SAM, None).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    // Jordan is an Engineer but decides through the group
    let work = my_work(&app, JORDAN).await;
    assert_eq!(work["counts"]["waiting"], 1);
    let (status, body) = post(&app, &bolt["id"], "approve", JORDAN, None).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    assert_eq!(body["lifecycle_state"], "InReview");
    // Priya isn't in the group
    let (status, _) = post(&app, &bolt["id"], "approve", PRIYA, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = post(&app, &bolt["id"], "approve", ALEX, None).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    assert_eq!(body["lifecycle_state"], "Released");

    // Group used by a flow can't be deleted
    let (status, _) = send(
        &app,
        Method::DELETE,
        &format!("/api/groups/{}", id(&g)),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[sqlx::test(migrations = "./migrations")]
async fn emptied_group_blocks_submit(pool: PgPool) {
    let app = build_router(pool);
    let bolt = parts_with_bolt(&app).await;
    let g = create_group(&app, "Solo", json!([SAM])).await;
    let (status, body) = send(
        &app,
        Method::PUT,
        "/api/item-types/parts/approval-flow",
        Some(PRIYA),
        Some(json!({ "steps": [{ "name": "Review", "rule": "any", "group_ids": [g["id"]] }] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    // Sam is the only member and the submitter: nobody can approve
    let (status, body) = post(&app, &bolt["id"], "submit", SAM, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{}", body);
}

#[sqlx::test(migrations = "./migrations")]
async fn my_work_sections(pool: PgPool) {
    let app = build_router(pool);
    create_type(
        &app,
        "Parts",
        "PRT",
        json!([
            { "name": "Name", "data_type": "text" },
            { "name": "Material", "data_type": "text", "is_required": false }
        ]),
    )
    .await;
    let bolt = create_item(
        &app,
        "parts",
        Some(SAM),
        json!({ "properties": { "name": "Bolt" } }),
    )
    .await;
    let nut = create_item(
        &app,
        "parts",
        Some(SAM),
        json!({ "properties": { "name": "Nut" } }),
    )
    .await;
    // Make Material required after the fact: both break the rule
    let ty = get(&app, "/api/item-types/parts").await;
    let material = ty["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["key"] == "material")
        .unwrap()
        .clone();
    let (status, _) = send(
        &app,
        Method::PATCH,
        &format!("/api/item-types/parts/fields/{}", id(&material)),
        None,
        Some(json!({ "is_required": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Sam owns both as creator
    let work = my_work(&app, SAM).await;
    assert_eq!(work["counts"]["owned"], 2);
    assert_eq!(work["counts"]["problems"], 2);
    assert_eq!(work["counts"]["in_progress"], 2);
    assert_eq!(
        work["problems"][0]["problems"][0]["kind"],
        "missing_required"
    );
    assert_eq!(work["problems"][0]["problems"][0]["field_name"], "Material");

    // The table goes to a group Jordan is in; Nut keeps Sam as its own owner
    let g = create_group(&app, "Pump team", json!([JORDAN])).await;
    set_table_owner(&app, "parts", group(&g)).await;
    set_owner(&app, SAM, vec![id(&nut)], user(SAM)).await;
    let work = my_work(&app, JORDAN).await;
    assert_eq!(work["counts"]["owned"], 1);
    assert_eq!(work["in_progress"][0]["id"], bolt["id"]);
    let work = my_work(&app, SAM).await;
    assert_eq!(work["counts"]["owned"], 1);
    assert_eq!(work["in_progress"][0]["id"], nut["id"]);

    // Priya has nothing owned, one approval waiting
    post(&app, &nut["id"], "submit", SAM, None).await;
    let work = my_work(&app, PRIYA).await;
    assert_eq!(work["counts"]["owned"], 0);
    assert_eq!(work["counts"]["waiting"], 1);
    assert_eq!(work["waiting"][0]["item"]["id"], nut["id"]);
}
