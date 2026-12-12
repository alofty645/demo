# Build stage
FROM rust:1-slim-bookworm AS builder

WORKDIR /app

# Install build dependencies
RUN apt-get update && apt-get install -y pkg-config libssl-dev && rm -rf /var/lib/apt/lists/*

# Copy manifests for dependency caching
COPY Cargo.toml Cargo.lock ./

# Create dummy files to build dependencies
RUN mkdir src && \
    echo "pub fn build_router(_pool: sqlx::PgPool) -> axum::Router { todo!() }" > src/lib.rs && \
    echo "fn main() {}" > src/main.rs

# Copy migrations early - sqlx::migrate! macro reads them at compile time
COPY migrations ./migrations

# Build dependencies only
RUN cargo build --release && rm -rf src

# Copy real source code
COPY src ./src

# Touch files to trigger rebuild of our code only
RUN touch src/lib.rs src/main.rs

# Build the application
RUN cargo build --release

# Runtime stage
FROM debian:bookworm-slim

WORKDIR /app

# Install runtime dependencies
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --system --gid 10001 app \
    && useradd --system --uid 10001 --gid app --no-create-home --shell /usr/sbin/nologin app

# Copy the binaries from builder (mock-windchill is the demo stand-in for Windchill)
COPY --from=builder /app/target/release/plm-api /app/plm-api
COPY --from=builder /app/target/release/mock-windchill /app/mock-windchill

# Run as an unprivileged user
USER app:app

# Expose port
EXPOSE 8080

# Health check
HEALTHCHECK --interval=5s --timeout=3s --start-period=10s --retries=3 \
    CMD curl -fsS http://localhost:8080/api/health || exit 1

# Run the application
CMD ["/app/plm-api"]
