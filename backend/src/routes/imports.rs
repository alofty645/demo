use std::collections::HashMap;

use axum::{extract::Multipart, Json};
use serde::Serialize;
use serde_json::Value;

use crate::error::AppResult;
use crate::import::{parse, read_upload};

#[derive(Serialize)]
pub struct Preview {
    pub headers: Vec<String>,
    pub sample_rows: Vec<Vec<Value>>,
    pub row_count: usize,
    pub guessed_types: HashMap<String, &'static str>,
}

/// `POST /api/imports/preview`: headers, the first 20 rows and a type guess
/// per column, so the client can build the mapping screen.
pub async fn preview(multipart: Multipart) -> AppResult<Json<Preview>> {
    let upload = read_upload(multipart).await?;
    let sheet = parse::parse_upload(&upload.filename, &upload.bytes)?;
    Ok(Json(Preview {
        guessed_types: parse::guess_types(&sheet),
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
