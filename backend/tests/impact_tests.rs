//! Impact view: what a change to a record, or a Windchill change notice, reaches.

mod common;

use std::sync::Arc;

use axum::http::{Method, StatusCode};
use common::*;
use plm_api::{
    auth::AuthMode,
    build_router, build_router_with,
    seed::run_seeder,
    windchill::{mock::MockWindchill, WindchillClient, WindchillConfig, WindchillState},
};
use serde_json::{json, Value};
use sqlx::PgPool;

fn records(impact: &Value) -> &Vec<Value> {
    impact["records"].as_array().unwrap()
}

fn find<'a>(impact: &'a Value, code: &str) -> &'a Value {
    records(impact)
        .iter()
        .find(|r| r["item_code"] == code)
        .unwrap_or_else(|| panic!("{} not affected: {}", code, impact))
}

/// Components ← Builds (multi link) ← Checks, plus a second build path.
async fn small_product(app: &axum::Router) -> (Value, Value, Value, Value) {
    create_type(
        app,
        "Components",
        "CMP",
        json!([{ "name": "Name", "data_type": "text" }]),
    )
    .await;
    let components = get(app, "/api/item-types/components").await;
    create_type(
        app,
        "Builds",
        "BLD",
        json!([
            { "name": "Name", "data_type": "text" },
            { "name": "Uses", "data_type": "record_link",
              "config": { "target_item_type_id": components["id"], "allow_multiple": true } }
        ]),
    )
    .await;
    let builds = get(app, "/api/item-types/builds").await;
    create_type(
        app,
        "Checks",
        "CHK",
        json!([
            { "name": "Name", "data_type": "text" },
            { "name": "Builds", "data_type": "record_link",
              "config": { "target_item_type_id": builds["id"], "allow_multiple": true } }
        ]),
    )
    .await;

    let valve = create_item(
        app,
        "components",
        None,
        json!({ "properties": { "name": "Valve" } }),
    )
    .await;
    let _unrelated = create_item(
        app,
        "components",
        None,
        json!({ "properties": { "name": "Gasket" } }),
    )
    .await;
    let build_a = create_item(
        app,
        "builds",
        None,
        json!({ "properties": { "name": "Skid A" }, "links": { "uses": [id(&valve)] } }),
    )
    .await;
    let build_b = create_item(
        app,
        "builds",
        None,
        json!({ "properties": { "name": "Skid B" }, "links": { "uses": [id(&valve)] } }),
    )
    .await;
    let check = create_item(
        app,
        "checks",
        None,
        json!({ "properties": { "name": "Pressure test" },
                "links": { "builds": [id(&build_a), id(&build_b)] } }),
    )
    .await;
    (valve, build_a, build_b, check)
}

#[sqlx::test(migrations = "./migrations")]
async fn test_impact_walks_back_through_links(pool: PgPool) {
    let app = build_router(pool);
    let (valve, build_a, build_b, check) = small_product(&app).await;

    let impact = get(&app, &format!("/api/impact?focus={}", id(&valve))).await;
    assert_eq!(impact["source"]["kind"], "record");
    assert_eq!(impact["source"]["record"]["item_code"], valve["item_code"]);
    assert_eq!(impact["changed"].as_array().unwrap().len(), 1);
    assert_eq!(impact["counts"]["total"], 3);
    assert_eq!(impact["counts"]["by_distance"], json!([2, 1]));
    assert_eq!(impact["counts"]["draft"], 3);

    let a = find(&impact, build_a["item_code"].as_str().unwrap());
    assert_eq!(a["distance"], 1);
    assert_eq!(a["via"]["field_name"], "Uses");
    assert_eq!(a["via"]["target_code"], valve["item_code"]);
    assert_eq!(a["path"], json!([valve["item_code"]]));
    assert!(find(&impact, build_b["item_code"].as_str().unwrap())["distance"] == 1);

    // The check is reached through both builds: shortest path, and a count of the rest
    let c = find(&impact, check["item_code"].as_str().unwrap());
    assert_eq!(c["distance"], 2);
    assert_eq!(c["via_count"], 2);
    assert_eq!(c["path"].as_array().unwrap().len(), 2);
    assert_eq!(c["via"]["field_name"], "Builds");

    // Records the valve itself links to (none here) and unrelated records stay out
    assert!(records(&impact).iter().all(|r| r["label"] != "Gasket"));
    let tables: Vec<&str> = impact["tables"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["slug"].as_str().unwrap())
        .collect();
    assert_eq!(tables, vec!["builds", "checks"]);

    // Depth limits the walk
    let near = get(&app, &format!("/api/impact?focus={}&depth=1", id(&valve))).await;
    assert_eq!(near["counts"]["total"], 2);

    // A record nothing depends on has no impact
    let top = get(&app, &format!("/api/impact?focus={}", id(&check))).await;
    assert_eq!(top["counts"]["total"], 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_impact_follows_older_revisions_and_reports_state(pool: PgPool) {
    let app = build_router(pool);
    let (valve, build_a, _, _) = small_product(&app).await;
    // Release the build, so its link is pinned to the valve's Rev A
    let (status, body) = submit_and_release(&app, id(&valve)).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    let fresh = get_item(&app, id(&build_a)).await;
    let (status, body) = submit_and_release(&app, id(&fresh)).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    // Revise the valve: the pinned link still lands on the record
    let (status, rev_b) = post(&app, &valve["id"], "revise", SAM, None).await;
    assert_eq!(status, StatusCode::OK, "{}", rev_b);

    // Asking about the old revision answers for the record's latest
    let impact = get(&app, &format!("/api/impact?focus={}", id(&valve))).await;
    assert_eq!(impact["source"]["record"]["revision"], "B");
    let a = find(&impact, build_a["item_code"].as_str().unwrap());
    assert_eq!(a["lifecycle_state"], "Released");
    assert_eq!(a["via"]["pinned_target_revision"], "A");
    assert_eq!(impact["counts"]["released"], 1);
    // Skid B tracked the latest revision, so the revise flagged its link
    assert!(
        impact["counts"]["suspect"].as_u64().unwrap() >= 1,
        "{}",
        impact
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn test_impact_bad_requests(pool: PgPool) {
    let app = build_router(pool);
    let (valve, ..) = small_product(&app).await;
    for uri in [
        "/api/impact".to_string(),
        format!("/api/impact?focus={}&change_notice=CN-1", id(&valve)),
        format!("/api/impact?focus={}&depth=0", id(&valve)),
        format!("/api/impact?focus={}&depth=11", id(&valve)),
    ] {
        let (status, body) = send(&app, Method::GET, &uri, None, None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{} {}", uri, body);
    }
    let (status, _) = send(
        &app,
        Method::GET,
        "/api/impact?focus=01900000-0000-7000-8000-000000000000",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(
        &app,
        Method::GET,
        "/api/impact?change_notice=CN-99999",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_seeded_part_reaches_assemblies_requirements_and_tests(pool: PgPool) {
    run_seeder(&pool).await.unwrap();
    let app = build_router(pool);
    let found = get(&app, "/api/search?q=BRK-1003&type=parts").await;
    let part = found
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["item_code"] == "BRK-1003")
        .unwrap()
        .clone();
    let impact = get(&app, &format!("/api/impact?focus={}", id(&part))).await;
    let slug_at = |d: u64| -> std::collections::HashSet<String> {
        records(&impact)
            .iter()
            .filter(|r| r["distance"] == d)
            .map(|r| r["type_slug"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(slug_at(1), ["assemblies".to_string()].into());
    assert_eq!(slug_at(2), ["requirements".to_string()].into());
    assert_eq!(slug_at(3), ["tests".to_string()].into());
    // Every path starts at the part and is one step per hop
    for r in records(&impact) {
        let path = r["path"].as_array().unwrap();
        assert_eq!(path.len() as u64, r["distance"].as_u64().unwrap());
        assert_eq!(path[0], "BRK-1003");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn test_change_notice_starts_from_what_it_changed(pool: PgPool) {
    let mock = MockWindchill::new("plm-reader", "pw");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router = mock.router();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let url = format!("http://{addr}/Windchill");
    let config = WindchillConfig::from_lookup(|k| match k {
        "WINDCHILL_URL" => Some(url.clone()),
        "WINDCHILL_USER" => Some("plm-reader".to_string()),
        "WINDCHILL_PASSWORD" => Some("pw".to_string()),
        _ => None,
    })
    .unwrap()
    .unwrap();
    let wc = Arc::new(WindchillClient::new(config).unwrap());
    plm_api::seed::run_seeder_with(&pool, Some(wc.clone()))
        .await
        .unwrap();
    let app = build_router_with(pool, AuthMode::Demo, WindchillState(Some(wc)));

    let notices = get(&app, "/api/impact/change-notices").await;
    let cn = notices
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["number"] == "CN-24001")
        .unwrap_or_else(|| panic!("{}", notices));
    assert!(cn["changed_count"].as_i64().unwrap() >= 1);
    assert_eq!(cn["changed"][0]["code"], "BRK-1001");
    assert_eq!(cn["changed"][0]["name"], "Pump mounting bracket");

    // Case and spaces don't matter
    let impact = get(&app, "/api/impact?change_notice=%20cn-24001").await;
    assert_eq!(impact["source"]["kind"], "change_notice");
    assert_eq!(impact["source"]["number"], "CN-24001");
    let changed = impact["changed"].as_array().unwrap();
    assert_eq!(changed.len() as i64, cn["changed_count"].as_i64().unwrap());
    assert!(changed
        .iter()
        .all(|c| c["type_slug"] == "windchill-parts" && c["distance"] == 0));
    assert!(changed.iter().any(|c| c["item_code"] == "BRK-1001"));

    // Windchill part, then our part, its assemblies, their requirements, their tests
    let at = |d: u64| -> std::collections::HashSet<String> {
        records(&impact)
            .iter()
            .filter(|r| r["distance"] == d)
            .map(|r| r["type_slug"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(at(1), ["parts".to_string()].into());
    assert_eq!(at(2), ["assemblies".to_string()].into());
    assert!(at(3).contains("requirements"));
    assert!(at(4).contains("tests"));
    let our_part = find(&impact, "BRK-1001");
    assert_eq!(our_part["type_slug"], "parts");
    assert_eq!(our_part["via"]["field_name"], "Windchill part");

    // Once the change notice is copied in, picking its record gives the same answer
    let (status, hit) = send(
        &app,
        Method::POST,
        "/api/windchill/resolve",
        Some(SAM),
        Some(json!({ "type": "change_notice", "number": "CN-24001" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", hit);
    let by_record = get(
        &app,
        &format!("/api/impact?focus={}", hit["item_id"].as_str().unwrap()),
    )
    .await;
    assert_eq!(by_record["source"]["kind"], "change_notice");
    assert_eq!(by_record["source"]["record"]["item_code"], "CN-24001");
    assert_eq!(by_record["counts"]["total"], impact["counts"]["total"]);
    let notices = get(&app, "/api/impact/change-notices").await;
    let cn = notices
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["number"] == "CN-24001")
        .unwrap();
    assert_eq!(cn["record_id"], hit["item_id"]);
}
