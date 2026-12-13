mod common;

use axum::http::{Method, StatusCode};
use common::*;
use plm_api::build_router;
use serde_json::{json, Value};
use sqlx::PgPool;

struct Fixture {
    app: axum::Router,
    acme: Value,
    bolt: Value,
    cogs: Value,
}

/// Suppliers (Acme, Bolt Co, Cogs Ltd) and Parts with a multi-record
/// "Suppliers" link plus a lookup of the supplier names through it.
async fn fixture(pool: PgPool) -> Fixture {
    let app = build_router(pool);
    let suppliers = create_table(
        &app,
        json!({ "name": "Suppliers", "code_prefix": "SUP", "fields": [{ "name": "Name", "data_type": "text" }] }),
    )
    .await;
    let acme = create_record(
        &app,
        "suppliers",
        json!({ "properties": { "name": "Acme" } }),
    )
    .await;
    let bolt = create_record(
        &app,
        "suppliers",
        json!({ "properties": { "name": "Bolt Co" } }),
    )
    .await;
    let cogs = create_record(
        &app,
        "suppliers",
        json!({ "properties": { "name": "Cogs Ltd" } }),
    )
    .await;

    create_table(
        &app,
        json!({
            "name": "Parts",
            "code_prefix": "PRT",
            "fields": [
                { "name": "Name", "data_type": "text" },
                { "name": "Suppliers", "data_type": "record_link",
                  "config": { "target_item_type_id": suppliers["id"], "allow_multiple": true } },
                { "name": "Main Supplier", "data_type": "record_link",
                  "config": { "target_item_type_id": suppliers["id"] } }
            ]
        }),
    )
    .await;
    post_ok(
        &app,
        "/api/item-types/parts/fields",
        json!({ "name": "Supplier Names", "data_type": "lookup",
                "config": { "link_field_key": "suppliers", "target_field_key": "name" } }),
    )
    .await;
    Fixture {
        app,
        acme,
        bolt,
        cogs,
    }
}

fn codes(links: &Value) -> Vec<String> {
    links
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["target_item_code"].as_str().unwrap().to_string())
        .collect()
}

#[sqlx::test(migrations = "./migrations")]
async fn test_multi_link_create_and_hydrate_order(pool: PgPool) {
    let f = fixture(pool).await;
    let part = create_record(
        &f.app,
        "parts",
        json!({ "properties": { "name": "Bracket" }, "links": { "suppliers": [id(&f.bolt), id(&f.acme)], "main_supplier": id(&f.cogs) } }),
    )
    .await;
    assert_eq!(
        codes(&part["links"]["suppliers"]),
        vec!["SUP-002", "SUP-001"]
    );
    assert_eq!(
        part["links"]["main_supplier"]["target_item_code"],
        "SUP-003"
    );

    let (_, rows) = send(
        &f.app,
        Method::GET,
        "/api/item-types/parts/items",
        None,
        None,
    )
    .await;
    assert_eq!(
        codes(&rows[0]["links"]["suppliers"]),
        vec!["SUP-002", "SUP-001"]
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn test_multi_link_patch_replaces_set(pool: PgPool) {
    let f = fixture(pool).await;
    let part = create_record(
        &f.app,
        "parts",
        json!({ "links": { "suppliers": [id(&f.acme), id(&f.bolt)] } }),
    )
    .await;

    let (status, edited) = patch_item(
        &f.app,
        &part,
        json!({ "links": { "suppliers": [id(&f.bolt), id(&f.cogs)] } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", edited);
    assert_eq!(
        codes(&edited["links"]["suppliers"]),
        vec!["SUP-002", "SUP-003"]
    );

    let (_, audit) = send(
        &f.app,
        Method::GET,
        &format!("/api/items/{}/audit", id(&part)),
        None,
        None,
    )
    .await;
    let link_actions: Vec<(String, Value, Value)> = audit
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["changed_at"] == edited["updated_at"])
        .map(|a| {
            (
                a["action"].as_str().unwrap().to_string(),
                a["old_value"].clone(),
                a["new_value"].clone(),
            )
        })
        .collect();
    assert_eq!(link_actions.len(), 2, "{:?}", link_actions);
    assert!(link_actions.contains(&("REMOVE_LINK".into(), json!(id(&f.acme)), Value::Null)));
    assert!(link_actions.contains(&("ADD_LINK".into(), Value::Null, json!(id(&f.cogs)))));

    // Link rows also name the linked record, in the record audit and in Activity
    let targets: Vec<&str> = audit
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["changed_at"] == edited["updated_at"])
        .map(|a| a["link_target"].as_str().unwrap())
        .collect();
    assert!(targets.contains(&"SUP-001 Rev A"), "{:?}", targets);
    assert!(targets.contains(&"SUP-003 Rev A"), "{:?}", targets);
    let activity = get(&f.app, "/api/activity?action=ADD_LINK,REMOVE_LINK").await;
    assert!(activity["entries"]
        .as_array()
        .unwrap()
        .iter()
        .all(|e| e["link_target"]
            .as_str()
            .is_some_and(|t| t.starts_with("SUP-"))));

    // Null clears the whole set
    let (status, cleared) =
        patch_item(&f.app, &edited, json!({ "links": { "suppliers": null } })).await;
    assert_eq!(status, StatusCode::OK);
    assert!(cleared["links"].get("suppliers").is_none());
}

#[sqlx::test(migrations = "./migrations")]
async fn test_multi_link_duplicate_target_rejected(pool: PgPool) {
    let f = fixture(pool).await;
    let (status, res) = send(
        &f.app,
        Method::POST,
        "/api/item-types/parts/items",
        None,
        Some(json!({ "links": { "suppliers": [id(&f.acme), id(&f.acme)] } })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(res["error"]["details"]["suppliers"].is_string());
}

#[sqlx::test(migrations = "./migrations")]
async fn test_single_link_rejects_array(pool: PgPool) {
    let f = fixture(pool).await;
    for links in [json!([id(&f.acme)]), json!([id(&f.acme), id(&f.bolt)])] {
        let (status, res) = send(
            &f.app,
            Method::POST,
            "/api/item-types/parts/items",
            None,
            Some(json!({ "links": { "main_supplier": links } })),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(res["error"]["details"]["main_supplier"].is_string());
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn test_lookup_through_multi_link_joins_values(pool: PgPool) {
    let f = fixture(pool).await;
    let part = create_record(
        &f.app,
        "parts",
        json!({ "links": { "suppliers": [id(&f.acme), id(&f.bolt)] } }),
    )
    .await;
    assert_eq!(part["lookups"]["supplier_names"], "Acme, Bolt Co");
    let empty_part = create_record(&f.app, "parts", empty()).await;
    assert_eq!(empty_part["lookups"]["supplier_names"], Value::Null);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_release_pins_each_multi_link(pool: PgPool) {
    let f = fixture(pool).await;
    let part = create_record(
        &f.app,
        "parts",
        json!({ "links": { "suppliers": [id(&f.acme), id(&f.bolt)] } }),
    )
    .await;
    let (status, released) = submit_and_release(&f.app, id(&part)).await;
    assert_eq!(status, StatusCode::OK, "{}", released);
    for link in released["links"]["suppliers"].as_array().unwrap() {
        assert_eq!(link["pinned_target_revision"], "A");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn test_revise_marks_each_multi_link_suspect(pool: PgPool) {
    let db = pool.clone();
    let f = fixture(pool).await;
    let part = create_record(
        &f.app,
        "parts",
        json!({ "links": { "suppliers": [id(&f.acme), id(&f.bolt), id(&f.cogs)] } }),
    )
    .await;

    // Revise two of the three suppliers; the Draft part's links follow and go suspect
    for s in [&f.acme, &f.bolt] {
        let (status, _) = submit_and_release(&f.app, id(s)).await;
        assert_eq!(status, StatusCode::OK);
        let (status, _) = send(
            &f.app,
            Method::POST,
            &format!("/api/items/{}/revise", id(s)),
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
    }

    let part = get_item(&f.app, id(&part)).await;
    let links = part["links"]["suppliers"].as_array().unwrap();
    let flags: Vec<(String, bool)> = links
        .iter()
        .map(|l| {
            (
                l["target_revision"].as_str().unwrap().to_string(),
                l["is_suspect"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        flags,
        vec![("B".into(), true), ("B".into(), true), ("A".into(), false)]
    );

    // Release is blocked until each suspect link is cleared
    let (status, _) = submit_and_release(&f.app, id(&part)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let first = links[0]["link_id"].as_str().unwrap();
    send(
        &f.app,
        Method::POST,
        &format!("/api/links/{}/clear-suspect", first),
        None,
        None,
    )
    .await;
    // Clearing writes its audit row and outbox event; clearing again changes
    // nothing and writes neither
    let counts = || async {
        let audit: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM audit_logs WHERE action = 'CLEAR_SUSPECT'")
                .fetch_one(&db)
                .await
                .unwrap();
        let outbox: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM outbox_events WHERE event_type = 'LINK_SUSPECT_CLEARED'",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        (audit, outbox)
    };
    assert_eq!(counts().await, (1, 1));
    let (status, _) = send(
        &f.app,
        Method::POST,
        &format!("/api/links/{}/clear-suspect", first),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(counts().await, (1, 1));
    let (status, _) = submit_and_release(&f.app, id(&part)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let second = links[1]["link_id"].as_str().unwrap();
    send(
        &f.app,
        Method::POST,
        &format!("/api/links/{}/clear-suspect", second),
        None,
        None,
    )
    .await;
    let (status, released) = submit_and_release(&f.app, id(&part)).await;
    assert_eq!(status, StatusCode::OK, "{}", released);

    // A new revision of the part copies all three links in order
    let (status, rev_b) = send(
        &f.app,
        Method::POST,
        &format!("/api/items/{}/revise", id(&part)),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        codes(&rev_b["links"]["suppliers"]),
        vec!["SUP-001", "SUP-002", "SUP-003"]
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn test_disable_allow_multiple_with_data_returns_409(pool: PgPool) {
    let f = fixture(pool).await;
    let part = create_record(
        &f.app,
        "parts",
        json!({ "links": { "suppliers": [id(&f.acme), id(&f.bolt)] } }),
    )
    .await;
    let (_, table) = send(&f.app, Method::GET, "/api/item-types/parts", None, None).await;
    let field = table["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["key"] == "suppliers")
        .unwrap();
    let uri = format!(
        "/api/item-types/parts/fields/{}",
        field["id"].as_str().unwrap()
    );

    let (status, _) = send(
        &f.app,
        Method::PATCH,
        &uri,
        None,
        Some(json!({ "config": { "allow_multiple": false } })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let (status, _) = patch_item(
        &f.app,
        &part,
        json!({ "links": { "suppliers": [id(&f.acme)] } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, updated) = send(
        &f.app,
        Method::PATCH,
        &uri,
        None,
        Some(json!({ "config": { "allow_multiple": false } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", updated);
    assert!(updated["config"].get("allow_multiple").is_none());
    assert_eq!(
        updated["config"]["target_item_type_id"],
        field["config"]["target_item_type_id"]
    );

    let part = get_item(&f.app, id(&part)).await;
    assert_eq!(part["links"]["suppliers"]["target_item_code"], "SUP-001");
}

#[sqlx::test(migrations = "./migrations")]
async fn test_graph_inbound_counts_multi_links(pool: PgPool) {
    let f = fixture(pool).await;
    create_record(
        &f.app,
        "parts",
        json!({ "links": { "suppliers": [id(&f.acme), id(&f.bolt)] } }),
    )
    .await;
    create_record(
        &f.app,
        "parts",
        json!({ "links": { "suppliers": [id(&f.acme)], "main_supplier": id(&f.acme) } }),
    )
    .await;

    let (_, graph) = send(
        &f.app,
        Method::GET,
        &format!("/api/items/{}/graph", id(&f.acme)),
        None,
        None,
    )
    .await;
    let inbound = graph["inbound"].as_array().unwrap();
    assert_eq!(inbound.len(), 1);
    assert_eq!(inbound[0]["items"].as_array().unwrap().len(), 3);

    let part = create_record(
        &f.app,
        "parts",
        json!({ "links": { "suppliers": [id(&f.acme), id(&f.bolt)] } }),
    )
    .await;
    let (_, graph) = send(
        &f.app,
        Method::GET,
        &format!("/api/items/{}/graph", id(&part)),
        None,
        None,
    )
    .await;
    assert_eq!(graph["outbound"].as_array().unwrap().len(), 2);
}
