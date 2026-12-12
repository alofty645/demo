//! Spreadsheet import: parse an uploaded file, then check (dry run) or
//! commit its rows into a table using the same rules as the API.

pub mod parse;
pub mod run;

use axum::extract::Multipart;

use crate::error::{AppError, AppResult};

/// The parts of an import upload: the file and, for runs, the options JSON.
pub struct Upload {
    pub filename: String,
    pub bytes: Vec<u8>,
    pub options: Option<String>,
}

pub async fn read_upload(mut multipart: Multipart) -> AppResult<Upload> {
    let mut file = None;
    let mut options = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| AppError::BadRequest(format!("Could not read the upload: {}", e)))?
    {
        match field.name() {
            Some("file") => {
                let filename = field.file_name().unwrap_or_default().to_string();
                let bytes = field.bytes().await.map_err(|e| {
                    AppError::BadRequest(format!("Could not read the upload: {}", e))
                })?;
                file = Some((filename, bytes.to_vec()));
            }
            Some("options") => {
                options = Some(field.text().await.map_err(|e| {
                    AppError::BadRequest(format!("Could not read the options: {}", e))
                })?);
            }
            _ => {}
        }
    }
    let (filename, bytes) =
        file.ok_or_else(|| AppError::BadRequest("Attach the file as 'file'".to_string()))?;
    Ok(Upload {
        filename,
        bytes,
        options,
    })
}
