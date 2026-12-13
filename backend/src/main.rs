use std::sync::Arc;

use plm_api::{
    auth::AuthMode,
    build_router_with, seed,
    windchill::{self, WindchillClient, WindchillConfig, WindchillState},
};
use sqlx::postgres::PgPoolOptions;
use std::env;
use tracing::info;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Initialize tracing
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "plm_api=debug,tower_http=debug".into()),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    // Read configuration
    let database_url = env::var("DATABASE_URL").expect("DATABASE_URL must be set");
    let bind_addr = env::var("BIND_ADDR").unwrap_or_else(|_| "0.0.0.0:8080".to_string());
    // Bad sign-in settings stop startup rather than falling back to demo mode.
    let auth_mode = AuthMode::from_env()?;
    info!("Sign-in mode: {}", auth_mode.name());
    // Windchill is off unless WINDCHILL_URL is set; half-set settings stop startup.
    let windchill = match WindchillConfig::from_env()? {
        Some(config) => {
            info!(
                "Windchill: {} as {} (read-only)",
                config.server_label(),
                config.username
            );
            Some(Arc::new(WindchillClient::new(config)?))
        }
        None => {
            info!("Windchill: off (WINDCHILL_URL not set)");
            None
        }
    };

    info!("Connecting to database...");

    // Create connection pool
    let pool = PgPoolOptions::new()
        .max_connections(10)
        .connect(&database_url)
        .await?;

    info!("Running migrations...");

    // Run migrations
    sqlx::migrate!("./migrations").run(&pool).await?;

    info!("Migrations complete");

    // Run seeder
    seed::run_seeder_with(&pool, windchill.clone()).await?;

    if let Some(wc) = &windchill {
        windchill::ensure_tables(&pool).await?;
        windchill::sync::spawn_scheduler(pool.clone(), wc.clone());
    }

    // Scheduled reports on shared dashboards (kept in the app; no email yet)
    plm_api::routes::dashboards::reports::spawn_scheduler(pool.clone());

    // Build router
    let app = build_router_with(pool, auth_mode, WindchillState(windchill));

    // Start server
    let listener = tokio::net::TcpListener::bind(&bind_addr).await?;
    info!("Server listening on {}", bind_addr);

    axum::serve(listener, app).await?;

    Ok(())
}
