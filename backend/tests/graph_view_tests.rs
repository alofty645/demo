mod common;

use axum::http::{Method, StatusCode};
use common::*;
use plm_api::{build_router, seed::run_seeder};
use serde_json::Value;
use sqlx::PgPool;

fn node<'a>(graph: &'a Value, code: &str) -> &'a Value {
    graph["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["item_code"] == code)
        .unwrap_or_else(|| panic!("no node {}", code))
}

async fn search_id(app: &axum::Router, slug: &str, code: &str) -> String {
    let found = get(app, &format!("/api/search?q={}&type={}", code, slug)).await;
    found
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["item_code"] == code)
        .map(|r| r["id"].as_str().unwrap().to_string())
        .unwrap_or_else(|| panic!("no {}", code))
}

#[sqlx::test(migrations = "./migrations")]
async fn test_whole_product_map_covers_every_table(pool: PgPool) {
    run_seeder(&pool).await.unwrap();
    let app = build_router(pool.clone());
    let graph = get(&app, "/api/graph").await;

    assert_eq!(graph["nodes"].as_array().unwrap().len(), 113);
    assert_eq!(graph["truncated"], false);
    assert!(graph["focus"].is_null());
    let tables: Vec<&str> = graph["tables"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["slug"].as_str().unwrap())
        .collect();
    assert_eq!(
        tables,
        vec!["assemblies", "parts", "requirements", "suppliers", "tests"]
    );

    // Every edge joins two nodes on the map
    let ids: std::collections::HashSet<&str> = graph["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap())
        .collect();
    let edges = graph["edges"].as_array().unwrap();
    assert!(edges.len() > 100, "{} edges", edges.len());
    for e in edges {
        assert!(ids.contains(e["source"].as_str().unwrap()), "{}", e);
        assert!(ids.contains(e["target"].as_str().unwrap()), "{}", e);
        assert!(!e["field_name"].as_str().unwrap().is_empty());
    }

    // The seeded revision of BRK-1003 leaves suspect links onto its new Rev B
    let bracket = node(&graph, "BRK-1003");
    assert_eq!(bracket["revision"], "B");
    assert!(
        bracket["suspect_links"].as_u64().unwrap() >= 1,
        "{}",
        bracket
    );
    let suspects: Vec<&Value> = edges.iter().filter(|e| e["is_suspect"] == true).collect();
    assert_eq!(
        graph["suspect_count"].as_u64().unwrap() as usize,
        suspects.len()
    );
    assert!(suspects.iter().any(|e| e["target"] == bracket["id"]));
}

#[sqlx::test(migrations = "./migrations")]
async fn test_focus_map_follows_links_both_ways(pool: PgPool) {
    run_seeder(&pool).await.unwrap();
    let app = build_router(pool.clone());

    // Focus on Rev A of the revised bracket: the map centres on its latest revision
    let rev_a: String = sqlx::query_scalar(
        "SELECT id::text FROM items WHERE item_code = 'BRK-1003' AND revision = 'A'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let one = get(&app, &format!("/api/graph?focus={}&depth=1", rev_a)).await;
    let centre = node(&one, "BRK-1003");
    assert_eq!(one["focus"], centre["id"]);
    assert_eq!(centre["distance"], 0);
    assert_eq!(one["depth"], 1);
    // Its supplier (outbound) and the assembly using it (inbound) are one hop away
    let tables: Vec<&str> = one["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["type_slug"].as_str().unwrap())
        .collect();
    assert!(tables.contains(&"suppliers"), "{:?}", tables);
    assert!(tables.contains(&"assemblies"), "{:?}", tables);
    for n in one["nodes"].as_array().unwrap() {
        assert!(n["distance"].as_u64().unwrap() <= 1);
    }
    assert!(one["suspect_count"].as_u64().unwrap() >= 1);

    // Two hops reaches further: the assembly's other parts
    let two = get(&app, &format!("/api/graph?focus={}", rev_a)).await;
    assert_eq!(two["depth"], 2);
    assert!(two["nodes"].as_array().unwrap().len() > one["nodes"].as_array().unwrap().len());

    // A supplier with nothing else around it still shows itself
    let acme = search_id(&app, "suppliers", "ACME").await;
    let around = get(&app, &format!("/api/graph?focus={}&depth=1", acme)).await;
    assert_eq!(node(&around, "ACME")["distance"], 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn test_graph_rejects_bad_requests(pool: PgPool) {
    let app = build_router(pool);
    let (status, _) = send(&app, Method::GET, "/api/graph?depth=0", None, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = send(&app, Method::GET, "/api/graph?depth=7", None, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = send(
        &app,
        Method::GET,
        "/api/graph?focus=00000000-0000-7000-8000-00000000abcd",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // An empty database draws an empty map
    let empty = get(&app, "/api/graph").await;
    assert_eq!(empty["nodes"].as_array().unwrap().len(), 0);
}
