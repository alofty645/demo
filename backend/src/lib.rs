pub mod actor;
pub mod audit;
pub mod data_quality;
pub mod error;
pub mod graph_engine;
pub mod import;
pub mod models;
pub mod routes;
pub mod schema_validator;
pub mod seed;

use axum::{
    extract::DefaultBodyLimit,
    routing::{delete, get, patch, post},
    Router,
};
use sqlx::PgPool;
use tower_http::{
    cors::{Any, CorsLayer},
    trace::TraceLayer,
};

/// Largest spreadsheet upload accepted by the import routes.
pub const IMPORT_FILE_LIMIT: usize = 10 * 1024 * 1024;

pub fn build_router(pool: PgPool) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    Router::new()
        // Health
        .route("/api/health", get(routes::health::health_check))
        // Demo users
        .route("/api/users", get(routes::users::list_users))
        // Search
        .route("/api/search", get(routes::search::search))
        // Item Types
        .route("/api/item-types", get(routes::item_types::list_item_types))
        .route(
            "/api/item-types",
            post(routes::item_types::create_item_type),
        )
        .route(
            "/api/item-types/{slug}",
            get(routes::item_types::get_item_type),
        )
        .route(
            "/api/item-types/{slug}/fields",
            post(routes::item_types::create_field),
        )
        .route(
            "/api/item-types/{slug}/fields/{field_id}",
            delete(routes::item_types::delete_field),
        )
        .route(
            "/api/item-types/{slug}/fields/{field_id}",
            patch(routes::item_types::update_field),
        )
        // Items by type
        .route(
            "/api/item-types/{slug}/items",
            get(routes::items::list_items),
        )
        .route(
            "/api/item-types/{slug}/items",
            post(routes::items::create_item),
        )
        .route(
            "/api/item-types/{slug}/items/bulk",
            patch(routes::items::bulk_update_items),
        )
        // Items by ID
        .route("/api/items/{id}", get(routes::items::get_item))
        .route("/api/items/{id}", patch(routes::items::update_item))
        .route("/api/items/{id}/release", post(routes::items::release_item))
        .route("/api/items/{id}/revise", post(routes::items::revise_item))
        .route("/api/items/{id}/submit", post(routes::items::submit_item))
        .route("/api/items/{id}/approve", post(routes::items::approve_item))
        .route("/api/items/{id}/reject", post(routes::items::reject_item))
        // Approvals and activity
        .route("/api/approvals", get(routes::items::list_approvals))
        .route("/api/activity", get(routes::activity::list_activity))
        .route("/api/items/{id}/graph", get(routes::items::get_item_graph))
        .route("/api/items/{id}/audit", get(routes::items::get_item_audit))
        // Spreadsheet import
        .route(
            "/api/imports/preview",
            post(routes::imports::preview).layer(DefaultBodyLimit::max(IMPORT_FILE_LIMIT)),
        )
        .route(
            "/api/item-types/{slug}/import",
            post(routes::imports::import_items).layer(DefaultBodyLimit::max(IMPORT_FILE_LIMIT)),
        )
        // Data quality
        .route("/api/quality", get(routes::quality::get_quality))
        .route(
            "/api/quality/{slug}/items",
            get(routes::quality::get_issue_items),
        )
        // Links
        .route(
            "/api/links/{id}/clear-suspect",
            post(routes::items::clear_suspect),
        )
        .layer(cors)
        .layer(TraceLayer::new_for_http())
        .with_state(pool)
}
