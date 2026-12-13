use std::sync::Arc;

use plm_api::{
    auth::AuthMode,
    build_router_full,
    design::DesignPolicy,
    rate_limit::RateLimits,
    seed,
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

    // Per-person limits on live Windchill calls and imports; bad values stop startup
    let rate_limits = RateLimits::from_env()?;
    info!(
        "Rate limits a minute per person: Windchill {}, imports {} (0 = off)",
        rate_limits.windchill_per_minute(),
        rate_limits.imports_per_minute()
    );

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

    // Demo data only when asked for (SEED_DEMO=true, set in .env.example),
    // so a first real deploy starts empty
    if seed::seed_demo_from_env()? {
        seed::run_seeder_with(&pool, windchill.clone()).await?;
    } else {
        info!("Demo data: off (SEED_DEMO is not true)");
    }

    if let Some(wc) = &windchill {
        windchill::ensure_tables(&pool).await?;
        windchill::sync::spawn_scheduler(pool.clone(), wc.clone());
    }

    // Scheduled reports on shared dashboards (kept in the app; no email yet)
    plm_api::routes::dashboards::reports::spawn_scheduler(pool.clone());

    // Build router
    let design_policy = DesignPolicy::from_env();
    info!(approvals = design_policy.approvals, "design changes");
    let app = build_router_full(
        pool.clone(),
        auth_mode,
        WindchillState(windchill),
        design_policy,
    )
    .layer(axum::Extension(rate_limits));

    // Start server
    let listener = tokio::net::TcpListener::bind(&bind_addr).await?;
    info!("Server listening on {}", bind_addr);

    // On Ctrl+C or SIGTERM (docker stop, a redeploy) stop taking new
    // connections and let requests in flight finish, so nobody's save or
    // import is cut off half way. Docker waits 10 s before it kills.
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    pool.close().await;
    info!("Server stopped");

    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(e) = tokio::signal::ctrl_c().await {
            tracing::error!("Cannot listen for Ctrl+C: {e}");
            std::future::pending::<()>().await;
        }
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(e) => {
                tracing::error!("Cannot listen for SIGTERM: {e}");
                std::future::pending::<()>().await;
            }
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    info!("Shutting down: finishing requests in flight");
}
