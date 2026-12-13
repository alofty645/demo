use std::collections::HashMap;

use axum::{
    extract::{Multipart, Path, Query, State},
    http::header,
    response::{IntoResponse, Response},
    Extension, Json,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgPool;

use crate::actor::Actor;
use crate::error::{AppError, AppResult};
use crate::import::run::{self, ImportOptions};
use crate::import::{parse, read_upload};
use crate::rate_limit::{self, Kind, RateLimits};
use crate::routes::items::hydrate::{get_fields_for_type, get_item_type_by_slug};

#[derive(Serialize)]
pub struct Preview {
    pub headers: Vec<String>,
    pub sample_rows: Vec<Vec<Value>>,
    pub row_count: usize,
    pub guessed_types: HashMap<String, &'static str>,
    /// Distinct values of each column guessed as `enum`
    pub enum_options: HashMap<String, Vec<String>>,
}

/// `POST /api/imports/preview`: headers, the first 20 rows and a type guess
/// per column, so the client can build the mapping screen.
pub async fn preview(
    limits: Option<Extension<RateLimits>>,
    actor: Actor,
    multipart: Multipart,
) -> AppResult<Json<Preview>> {
    rate_limit::check(&limits, Kind::Import, actor.id)?;
    let upload = read_upload(multipart).await?;
    let sheet = parse::parse_upload_blocking(upload.filename, upload.bytes).await?;
    let guessed_types = parse::guess_types(&sheet);
    Ok(Json(Preview {
        enum_options: parse::enum_options(&sheet, &guessed_types),
        guessed_types,
        sample_rows: sheet
            .rows
            .iter()
            .take(20)
            .map(|r| r.iter().map(|c| c.to_json()).collect())
            .collect(),
        row_count: sheet.rows.len(),
        headers: sheet.headers,
    }))
}

#[derive(Deserialize)]
pub struct ImportQuery {
    /// Defaults to a dry run; pass `dry_run=false` to save.
    pub dry_run: Option<bool>,
    /// `problems_csv` returns the problem rows as CSV instead of JSON.
    pub format: Option<String>,
}

/// `POST /api/item-types/{slug}/import`: check or commit a spreadsheet.
pub async fn import_items(
    State(pool): State<PgPool>,
    Path(slug): Path<String>,
    Query(query): Query<ImportQuery>,
    Extension(windchill): Extension<crate::windchill::WindchillState>,
    limits: Option<Extension<RateLimits>>,
    actor: Actor,
    multipart: Multipart,
) -> AppResult<Response> {
    rate_limit::check(&limits, Kind::Import, actor.id)?;
    let upload = read_upload(multipart).await?;
    let options: ImportOptions = serde_json::from_str(upload.options.as_deref().unwrap_or(""))
        .map_err(|e| {
            AppError::Validation(HashMap::from([(
                "options".to_string(),
                format!("Send the import options as JSON: {}", e),
            )]))
        })?;
    let sheet = parse::parse_upload_blocking(upload.filename, upload.bytes).await?;
    let csv = query.format.as_deref() == Some("problems_csv");
    // The problem list is always a dry run: nothing is saved twice
    let dry_run = csv || query.dry_run.unwrap_or(true);
    let result = run::run_import(
        &pool,
        &actor,
        &slug,
        &sheet,
        &options,
        dry_run,
        windchill.0.as_deref(),
    )
    .await?;

    if csv {
        let item_type = get_item_type_by_slug(&pool, &slug).await?;
        let fields = get_fields_for_type(&pool, item_type.id).await?;
        let bytes = run::problems_csv(&sheet, &result, &fields, options.id_column.as_deref())?;
        return Ok((
            [
                (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
                (
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"{}-problems.csv\"", slug),
                ),
            ],
            bytes,
        )
            .into_response());
    }
    Ok(Json(result).into_response())
}
