pub mod actor;
pub mod approvals;
pub mod attachments;
pub mod audit;
pub mod auth;
pub mod data_quality;
pub mod dates;
pub mod design;
pub mod error;
pub mod formula;
pub mod graph_engine;
pub mod import;
pub mod models;
pub mod owners;
pub mod rate_limit;
pub mod routes;
pub mod schema_validator;
pub mod seed;
pub mod snapshot;
pub mod windchill;

use std::time::Duration;

use axum::{
    extract::DefaultBodyLimit,
    http::{header, HeaderName, HeaderValue, Method, StatusCode},
    middleware,
    routing::{delete, get, patch, post, put},
    Router,
};
use sqlx::PgPool;
use tower_http::{
    catch_panic::CatchPanicLayer,
    cors::{AllowOrigin, CorsLayer},
    timeout::TimeoutLayer,
    trace::TraceLayer,
};

/// Largest request body accepted by ordinary routes.
pub const DEFAULT_BODY_LIMIT: usize = 1024 * 1024;

/// Largest request body accepted by the spreadsheet import route. Apply it on that
/// route with `.layer(DefaultBodyLimit::max(IMPORT_BODY_LIMIT))`.
pub const IMPORT_BODY_LIMIT: usize = 10 * 1024 * 1024;

/// Imports get longer: a 20,000-row file is checked row by row.
pub const IMPORT_TIMEOUT: Duration = Duration::from_secs(300);

/// Attachment uploads and downloads (up to 25 MB) get longer on slow links.
pub const ATTACHMENT_TIMEOUT: Duration = Duration::from_secs(120);

/// Requests that take longer than this are cut off with 408.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Origin allowed to call the API from a browser when `ALLOWED_ORIGIN` is not set.
pub const DEFAULT_ALLOWED_ORIGIN: &str = "http://localhost:3000";

fn cors_layer() -> CorsLayer {
    let origin = std::env::var("ALLOWED_ORIGIN").unwrap_or_else(|_| DEFAULT_ALLOWED_ORIGIN.into());
    let origin = HeaderValue::from_str(&origin).unwrap_or_else(|_| {
        tracing::warn!("ALLOWED_ORIGIN {origin:?} is not a valid header value, using default");
        HeaderValue::from_static(DEFAULT_ALLOWED_ORIGIN)
    });
    CorsLayer::new()
        // A list (not `exact`) so other origins get no allow-origin header at all.
        .allow_origin(AllowOrigin::list([origin]))
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PATCH,
            Method::PUT,
            Method::DELETE,
        ])
        .allow_headers([
            header::CONTENT_TYPE,
            header::AUTHORIZATION,
            HeaderName::from_static(actor::ACTING_AS_HEADER),
        ])
}

/// The router with demo identity (`X-Acting-As`), as tests and the seeder use it.
pub fn build_router(pool: PgPool) -> Router {
    build_router_with_auth(pool, auth::AuthMode::Demo)
}

/// The router with the given sign-in mode (`main` reads it from `AUTH_MODE`).
pub fn build_router_with_auth(pool: PgPool, mode: auth::AuthMode) -> Router {
    build_router_with(pool, mode, windchill::WindchillState::default())
}

/// The demo router with design approvals as given (tests of drafts turn them on).
pub fn build_router_with_design(pool: PgPool, policy: design::DesignPolicy) -> Router {
    build_router_full(
        pool,
        auth::AuthMode::Demo,
        windchill::WindchillState::default(),
        policy,
    )
}

/// The router with a sign-in mode and a Windchill connection (or none);
/// design changes apply directly (tests of other features, the seeder).
pub fn build_router_with(
    pool: PgPool,
    mode: auth::AuthMode,
    windchill: windchill::WindchillState,
) -> Router {
    build_router_full(
        pool,
        mode,
        windchill,
        design::DesignPolicy { approvals: false },
    )
}

/// Everything set: `main` passes `DesignPolicy::from_env()`.
pub fn build_router_full(
    pool: PgPool,
    mode: auth::AuthMode,
    windchill: windchill::WindchillState,
    design_policy: design::DesignPolicy,
) -> Router {
    let auth_layer = auth::AuthLayer {
        pool: pool.clone(),
        mode,
    };
    Router::new()
        // Health and sign-in settings (public in every mode)
        .route("/api/health", get(routes::health::health_check))
        .route("/api/auth/config", get(routes::users::auth_config))
        // Users and the current user
        .route("/api/users", get(routes::users::list_users))
        .route("/api/me", get(routes::users::me))
        // Search
        .route("/api/search", get(routes::search::search))
        // Item types (tables) and their fields
        .route(
            "/api/item-types",
            get(routes::item_types::list_item_types).post(routes::item_types::create_item_type),
        )
        .route(
            "/api/item-types/{slug}",
            get(routes::item_types::get_item_type),
        )
        .route(
            "/api/item-types/{slug}/fields",
            post(routes::item_types::create_field),
        )
        // The caller's table design draft (columns, rules, owner, flow)
        .route(
            "/api/item-types/{slug}/draft",
            post(routes::item_types::open_table_draft),
        )
        .route(
            "/api/item-types/{slug}/fields/{field_id}",
            patch(routes::item_types::update_field).delete(routes::item_types::delete_field),
        )
        // Conditional formatting rules of a table
        .route(
            "/api/item-types/{slug}/format-rules",
            get(routes::format_rules::get_format_rules).put(routes::format_rules::put_format_rules),
        )
        // Each person's saved grid views of a table
        .route(
            "/api/item-types/{slug}/views",
            get(routes::views::list_views).post(routes::views::create_view),
        )
        .route(
            "/api/item-types/{slug}/views/{view_id}",
            patch(routes::views::update_view).delete(routes::views::delete_view),
        )
        // Per-table dashboards
        .route(
            "/api/item-types/{slug}/dashboard",
            get(routes::dashboards::get_dashboard),
        )
        .route(
            "/api/item-types/{slug}/dashboard/charts",
            post(routes::dashboards::create_chart),
        )
        .route(
            "/api/item-types/{slug}/dashboard/charts/{chart_id}",
            patch(routes::dashboards::update_chart).delete(routes::dashboards::delete_chart),
        )
        .route(
            "/api/item-types/{slug}/dashboard/records",
            get(routes::dashboards::bucket_records),
        )
        .route(
            "/api/item-types/{slug}/dashboard/preview",
            post(routes::dashboards::preview_chart),
        )
        .route(
            "/api/item-types/{slug}/dashboard/values",
            get(routes::dashboards::column_values),
        )
        .route(
            "/api/item-types/{slug}/dashboard/order",
            put(routes::dashboards::reorder_charts),
        )
        .route(
            "/api/item-types/{slug}/dashboard/draft",
            post(routes::dashboards::open_table_dashboard_draft),
        )
        .route(
            "/api/dashboards/{id}/draft",
            post(routes::dashboards::shared::open_dashboard_draft),
        )
        .route(
            "/api/dashboards/{id}/owner",
            get(routes::design::get_dashboard_owner).put(routes::design::put_dashboard_owner),
        )
        .route(
            "/api/dashboards/{id}/approval-flow",
            get(routes::design::get_dashboard_flow).put(routes::design::put_dashboard_flow),
        )
        // Design drafts: review and decide changes to tables and dashboards
        .route("/api/design-drafts", get(routes::design::list_drafts))
        .route("/api/design-audit", get(routes::design::list_design_audit))
        .route("/api/design-drafts/{id}", get(routes::design::get_draft))
        .route(
            "/api/design-drafts/{id}/submit",
            post(routes::design::submit_draft),
        )
        .route(
            "/api/design-drafts/{id}/approve",
            post(routes::design::approve_draft),
        )
        .route(
            "/api/design-drafts/{id}/reject",
            post(routes::design::reject_draft),
        )
        .route(
            "/api/design-drafts/{id}/discard",
            post(routes::design::discard_draft),
        )
        // Shared dashboards (charts from several tables)
        .route(
            "/api/dashboards",
            get(routes::dashboards::shared::list_dashboards)
                .post(routes::dashboards::shared::create_dashboard),
        )
        .route(
            "/api/dashboards/{id}",
            get(routes::dashboards::shared::get_shared_dashboard)
                .patch(routes::dashboards::shared::update_dashboard)
                .delete(routes::dashboards::shared::delete_dashboard),
        )
        .route(
            "/api/dashboards/{id}/charts",
            post(routes::dashboards::shared::add_chart),
        )
        .route(
            "/api/dashboards/{id}/charts/{chart_id}",
            patch(routes::dashboards::shared::update_shared_chart)
                .delete(routes::dashboards::shared::delete_shared_chart),
        )
        .route(
            "/api/dashboards/{id}/order",
            put(routes::dashboards::shared::reorder_shared_charts),
        )
        .route(
            "/api/dashboards/{id}/values",
            get(routes::dashboards::shared::dashboard_values),
        )
        // Scheduled reports and kept snapshots of shared dashboards
        .route(
            "/api/dashboards/{id}/schedules",
            get(routes::dashboards::reports::list_schedules)
                .post(routes::dashboards::reports::create_schedule),
        )
        .route(
            "/api/dashboards/{id}/schedules/{schedule_id}",
            patch(routes::dashboards::reports::update_schedule)
                .delete(routes::dashboards::reports::delete_schedule),
        )
        .route(
            "/api/dashboards/{id}/schedules/{schedule_id}/run",
            post(routes::dashboards::reports::run_schedule_now),
        )
        .route(
            "/api/dashboards/{id}/snapshots",
            get(routes::dashboards::reports::list_snapshots)
                .post(routes::dashboards::reports::create_snapshot),
        )
        .route(
            "/api/snapshots/{id}",
            get(routes::dashboards::reports::get_snapshot)
                .delete(routes::dashboards::reports::delete_snapshot),
        )
        // Items by type
        .route(
            "/api/item-types/{slug}/items",
            get(routes::items::list_items).post(routes::items::create_item),
        )
        .route(
            "/api/item-types/{slug}/items/bulk",
            patch(routes::items::bulk_update_items),
        )
        // Items by ID (compare before {id} so "compare" never parses as an id)
        .route("/api/items/compare", get(routes::items::compare_revisions))
        .route("/api/items/owner", put(routes::owners::set_record_owner))
        .route(
            "/api/item-types/{slug}/owner",
            get(routes::owners::get_table_owner).put(routes::owners::set_table_owner),
        )
        // Groups and each person's work
        .route(
            "/api/groups",
            get(routes::groups::list_groups).post(routes::groups::create_group),
        )
        .route(
            "/api/groups/{id}",
            patch(routes::groups::update_group).delete(routes::groups::delete_group),
        )
        .route("/api/my-work", get(routes::my_work::my_work))
        .route(
            "/api/dashboard-notes/{id}/versions",
            get(routes::dashboards::notes::list_versions),
        )
        .route(
            "/api/items/{id}",
            get(routes::items::get_item).patch(routes::items::update_item),
        )
        .route("/api/items/{id}/graph", get(routes::items::get_item_graph))
        .route("/api/graph", get(routes::graph::get_graph))
        .route("/api/impact", get(routes::impact::get_impact))
        .route(
            "/api/impact/change-notices",
            get(routes::impact::list_change_notices),
        )
        .route("/api/items/{id}/audit", get(routes::items::get_item_audit))
        .route(
            "/api/items/{id}/revisions",
            get(routes::items::get_item_revisions),
        )
        .route("/api/items/{id}/release", post(routes::items::release_item))
        .route("/api/items/{id}/revise", post(routes::items::revise_item))
        .route("/api/items/{id}/submit", post(routes::items::submit_item))
        .route("/api/items/{id}/approve", post(routes::items::approve_item))
        .route("/api/items/{id}/reject", post(routes::items::reject_item))
        .route(
            "/api/items/{id}/approval",
            get(routes::items::get_item_approval),
        )
        // Baselines
        .route(
            "/api/item-types/{slug}/baselines",
            post(routes::baselines::create_baseline),
        )
        .route(
            "/api/baselines",
            get(routes::baselines::list_baselines).post(routes::baselines::create_multi_baseline),
        )
        .route("/api/baselines/{id}", get(routes::baselines::get_baseline))
        .route(
            "/api/baselines/{id}/compare",
            get(routes::baselines::compare_baseline),
        )
        // Approvals and activity
        .route("/api/approvals", get(routes::items::list_approvals))
        .route("/api/activity", get(routes::activity::list_activity))
        .route(
            "/api/approval-flows",
            get(routes::approval_flows::list_flows),
        )
        .route(
            "/api/item-types/{slug}/approval-flow",
            get(routes::approval_flows::get_flow).put(routes::approval_flows::put_flow),
        )
        // Notifications for the acting user
        .route(
            "/api/notifications",
            get(routes::notifications::list_notifications),
        )
        .route(
            "/api/notifications/read-all",
            post(routes::notifications::mark_all_read),
        )
        .route(
            "/api/notifications/{id}/read",
            post(routes::notifications::mark_read),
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
        // Windchill references (read-only) and sync
        .route("/api/windchill/status", get(routes::windchill::status))
        .route("/api/windchill/search", get(routes::windchill::search))
        .route("/api/windchill/resolve", post(routes::windchill::resolve))
        .route("/api/windchill/sync", post(routes::windchill::start_sync))
        .route("/api/windchill/runs/{id}", get(routes::windchill::get_run))
        .route(
            "/api/windchill/pulls",
            get(windchill::pulls::list).post(windchill::pulls::create),
        )
        .route(
            "/api/windchill/pulls/preview",
            post(windchill::pulls::preview),
        )
        .route(
            "/api/windchill/pulls/{id}",
            patch(windchill::pulls::update).delete(windchill::pulls::delete),
        )
        .route(
            "/api/item-types/{slug}/windchill-columns",
            post(routes::windchill::create_windchill_column),
        )
        .layer(DefaultBodyLimit::max(DEFAULT_BODY_LIMIT))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            REQUEST_TIMEOUT,
        ))
        // Spreadsheet import: bigger bodies and more time (20,000 rows go
        // through every rule), so these routes sit outside the limits above
        .merge(
            Router::new()
                .route("/api/imports/preview", post(routes::imports::preview))
                .route(
                    "/api/item-types/{slug}/import",
                    post(routes::imports::import_items),
                )
                .layer(DefaultBodyLimit::max(IMPORT_BODY_LIMIT))
                .layer(TimeoutLayer::with_status_code(
                    StatusCode::REQUEST_TIMEOUT,
                    IMPORT_TIMEOUT,
                )),
        )
        // File attachments: bodies up to 25 MB and time for slow connections
        .merge(
            Router::new()
                .route(
                    "/api/items/{id}/attachments",
                    get(routes::attachments::list_attachments)
                        .post(routes::attachments::upload_attachment),
                )
                .route(
                    "/api/attachments/{id}",
                    delete(routes::attachments::delete_attachment),
                )
                .route(
                    "/api/attachments/{id}/content",
                    get(routes::attachments::download_attachment),
                )
                .layer(DefaultBodyLimit::max(attachments::ATTACHMENT_BODY_LIMIT))
                .layer(TimeoutLayer::with_status_code(
                    StatusCode::REQUEST_TIMEOUT,
                    ATTACHMENT_TIMEOUT,
                )),
        )
        // Sign-in wraps every route, the import routes included.
        .layer(middleware::from_fn_with_state(
            auth_layer,
            auth::require_sign_in,
        ))
        .layer(axum::Extension(windchill))
        .layer(axum::Extension(design_policy))
        .layer(CatchPanicLayer::custom(error::panic_response))
        // Outside the timeout and panic layers so their bare responses get our JSON shape too.
        .layer(middleware::map_response(error::envelope_bare_errors))
        .layer(cors_layer())
        .layer(TraceLayer::new_for_http())
        .with_state(pool)
}
