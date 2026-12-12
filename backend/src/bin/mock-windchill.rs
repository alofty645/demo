//! A stand-in Windchill for demos and local development. NOT for production.
//! See `plm_api::windchill::mock` for what it answers.
//!
//!   WINDCHILL_MOCK_USER=plm-reader WINDCHILL_MOCK_PASSWORD=... cargo run --bin mock-windchill

use plm_api::windchill::mock::MockWindchill;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let user = std::env::var("WINDCHILL_MOCK_USER").unwrap_or_else(|_| "plm-reader".into());
    let password = std::env::var("WINDCHILL_MOCK_PASSWORD")
        .ok()
        .filter(|p| !p.is_empty())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "Set WINDCHILL_MOCK_PASSWORD (the stand-in checks it like Windchill would)"
            )
        })?;
    let bind = std::env::var("WINDCHILL_MOCK_BIND").unwrap_or_else(|_| "127.0.0.1:8090".into());
    let app = MockWindchill::new(&user, &password).router();
    let listener = tokio::net::TcpListener::bind(&bind).await?;
    println!("Windchill stand-in on http://{bind}/Windchill (demo only)");
    axum::serve(listener, app).await?;
    Ok(())
}
