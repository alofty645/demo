use plm_api::{auth::AuthMode, build_router_with_auth, seed};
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
    seed::run_seeder(&pool).await?;

    // Build router
    let app = build_router_with_auth(pool, auth_mode);

    // Start server
    let listener = tokio::net::TcpListener::bind(&bind_addr).await?;
    info!("Server listening on {}", bind_addr);

    axum::serve(listener, app).await?;

    Ok(())
}
