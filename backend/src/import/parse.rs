//! Read an uploaded .xlsx or .csv file into a header row and data rows.
//! Only the first worksheet is read. Formula cells carry their cached values.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;

use calamine::{open_workbook_auto_from_rs, Data, Reader};
use serde_json::Value;

use crate::error::{AppError, AppResult};

/// Most data rows one file may hold.
pub const MAX_ROWS: usize = 20_000;

#[derive(Debug, Clone, PartialEq)]
pub enum CellValue {
    Empty,
    Text(String),
    Number(f64),
    Bool(bool),
}

impl CellValue {
    /// The cell as the user would read it in the spreadsheet.
    pub fn as_text(&self) -> String {
        match self {
            CellValue::Empty => String::new(),
            CellValue::Text(s) => s.trim().to_string(),
            CellValue::Number(n) => format_number(*n),
            CellValue::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            CellValue::Empty => true,
            CellValue::Text(s) => s.trim().is_empty(),
            _ => false,
        }
    }

    /// A number, accepting numbers stored as text.
    pub fn as_number(&self) -> Option<f64> {
        match self {
            CellValue::Number(n) => Some(*n),
            CellValue::Text(s) => s.trim().parse::<f64>().ok().filter(|n| n.is_finite()),
            _ => None,
        }
    }

    /// A yes/no value, accepting common spellings stored as text.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            CellValue::Bool(b) => Some(*b),
            CellValue::Number(n) if *n == 1.0 => Some(true),
            CellValue::Number(n) if *n == 0.0 => Some(false),
            CellValue::Text(s) => match s.trim().to_lowercase().as_str() {
                "true" | "yes" | "y" | "1" => Some(true),
                "false" | "no" | "n" | "0" => Some(false),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn to_json(&self) -> Value {
        match self {
            CellValue::Empty => Value::Null,
            CellValue::Text(s) => Value::String(s.trim().to_string()),
            CellValue::Number(n) => serde_json::Number::from_f64(*n)
                .map(Value::Number)
                .unwrap_or(Value::Null),
            CellValue::Bool(b) => Value::Bool(*b),
        }
    }
}

/// 20001 -> "20,001".
pub fn group_thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Whole numbers without a trailing ".0" (part numbers typed as numbers).
pub fn format_number(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{}", n)
    }
}

#[derive(Debug, Clone)]
pub struct ParsedSheet {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<CellValue>>,
    /// Spreadsheet row number of each data row (the header is row 1).
    pub row_numbers: Vec<usize>,
}

fn file_error(message: String) -> AppError {
    AppError::Validation(HashMap::from([("file".to_string(), message)]))
}

/// Parse an upload by its extension: .xlsx/.xlsm/.xls/.ods or .csv.
pub fn parse_upload(filename: &str, bytes: &[u8]) -> AppResult<ParsedSheet> {
    let ext = filename
        .rsplit_once('.')
        .map(|(_, e)| e.to_lowercase())
        .unwrap_or_default();
    let grid = match ext.as_str() {
        "csv" => read_csv(bytes)?,
        "xlsx" | "xlsm" | "xls" | "ods" => read_workbook(bytes)?,
        _ => {
            return Err(AppError::BadRequest(
                "Upload an .xlsx or .csv file".to_string(),
            ))
        }
    };
    build_sheet(grid)
}

fn read_workbook(bytes: &[u8]) -> AppResult<Vec<Vec<CellValue>>> {
    let mut workbook = open_workbook_auto_from_rs(Cursor::new(bytes.to_vec()))
        .map_err(|e| file_error(format!("Could not read the spreadsheet: {}", e)))?;
    let range = workbook
        .worksheet_range_at(0)
        .ok_or_else(|| file_error("The spreadsheet has no sheets".to_string()))?
        .map_err(|e| file_error(format!("Could not read the first sheet: {}", e)))?;

    // Rows before the used range's start are blank; keep row numbers true
    let (start_row, start_col) = range.start().unwrap_or((0, 0));
    let mut grid: Vec<Vec<CellValue>> = vec![Vec::new(); start_row as usize];
    for row in range.rows() {
        let mut cells = vec![CellValue::Empty; start_col as usize];
        cells.extend(row.iter().map(cell_from_excel));
        grid.push(cells);
    }
    Ok(grid)
}

fn cell_from_excel(cell: &Data) -> CellValue {
    match cell {
        Data::Empty | Data::Error(_) => CellValue::Empty,
        Data::String(s) => CellValue::Text(s.clone()),
        Data::Int(i) => CellValue::Number(*i as f64),
        Data::Float(f) => CellValue::Number(*f),
        Data::Bool(b) => CellValue::Bool(*b),
        Data::DateTime(dt) => match dt.as_datetime() {
            Some(d) if dt.is_datetime() => {
                if d.time() == chrono::NaiveTime::MIN {
                    CellValue::Text(d.date().format("%Y-%m-%d").to_string())
                } else {
                    CellValue::Text(d.format("%Y-%m-%d %H:%M:%S").to_string())
                }
            }
            _ => CellValue::Number(dt.as_f64()),
        },
        Data::DateTimeIso(s) | Data::DurationIso(s) => CellValue::Text(s.clone()),
    }
}

/// Decode CSV text: UTF-8 (with or without BOM), falling back to
/// Windows-1252, which is what Excel's plain "CSV" save writes.
fn decode_text(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned(),
    }
}

fn read_csv(bytes: &[u8]) -> AppResult<Vec<Vec<CellValue>>> {
    let text = decode_text(bytes);
    // Excel in some locales writes ';'-separated CSV
    let first_line = text.lines().next().unwrap_or_default();
    let delimiter = if first_line.matches(';').count() > first_line.matches(',').count() {
        b';'
    } else {
        b','
    };
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .delimiter(delimiter)
        .from_reader(text.as_bytes());
    let mut grid = Vec::new();
    for record in reader.records() {
        let record = record.map_err(|e| file_error(format!("Could not read the CSV: {}", e)))?;
        grid.push(
            record
                .iter()
                .map(|s| {
                    if s.trim().is_empty() {
                        CellValue::Empty
                    } else {
                        CellValue::Text(s.to_string())
                    }
                })
                .collect(),
        );
    }
    Ok(grid)
}

/// Take the first non-blank row as headers, drop blank-named columns and
/// blank rows, and refuse duplicate column names and oversized files.
fn build_sheet(grid: Vec<Vec<CellValue>>) -> AppResult<ParsedSheet> {
    let mut rows = grid
        .into_iter()
        .enumerate()
        .filter(|(_, r)| r.iter().any(|c| !c.is_empty()));
    let Some((_, header_row)) = rows.next() else {
        return Err(file_error("The file is empty".to_string()));
    };

    // (column index, header name) for named columns only
    let columns: Vec<(usize, String)> = header_row
        .iter()
        .enumerate()
        .filter(|(_, c)| !c.is_empty())
        .map(|(i, c)| (i, c.as_text()))
        .collect();

    let mut seen = HashSet::new();
    let mut duplicates = Vec::new();
    for (_, name) in &columns {
        if !seen.insert(name.to_lowercase()) && !duplicates.contains(name) {
            duplicates.push(name.clone());
        }
    }
    if !duplicates.is_empty() {
        return Err(file_error(format!(
            "Column names must be different; repeated: {}",
            duplicates.join(", ")
        )));
    }

    let mut data = Vec::new();
    let mut row_numbers = Vec::new();
    for (index, row) in rows {
        let cells: Vec<CellValue> = columns
            .iter()
            .map(|(i, _)| row.get(*i).cloned().unwrap_or(CellValue::Empty))
            .collect();
        if cells.iter().all(|c| c.is_empty()) {
            continue;
        }
        data.push(cells);
        row_numbers.push(index + 1);
    }
    if data.len() > MAX_ROWS {
        return Err(file_error(format!(
            "File has {} rows; the limit is 20,000.",
            group_thousands(data.len())
        )));
    }

    Ok(ParsedSheet {
        headers: columns.into_iter().map(|(_, n)| n).collect(),
        rows: data,
        row_numbers,
    })
}

/// Guess each column's type from its values: boolean, number, date, enum (at most
/// 12 distinct values over at least 20 rows) or text.
pub fn guess_types(sheet: &ParsedSheet) -> HashMap<String, &'static str> {
    let mut guesses = HashMap::new();
    for (col, header) in sheet.headers.iter().enumerate() {
        let values: Vec<&CellValue> = sheet
            .rows
            .iter()
            .filter_map(|r| r.get(col))
            .filter(|c| !c.is_empty())
            .collect();
        let guess = if values.is_empty() {
            "text"
        } else if values
            .iter()
            .all(|c| matches!(c, CellValue::Bool(_)) || is_bool_word(c))
        {
            "boolean"
        } else if values.iter().all(|c| c.as_number().is_some()) {
            "number"
        } else if values
            .iter()
            .all(|c| crate::dates::parse_date(&c.as_text()).is_some())
        {
            "date"
        } else {
            let distinct: HashSet<String> =
                values.iter().map(|c| c.as_text().to_lowercase()).collect();
            if values.len() >= 20 && distinct.len() <= 12 {
                "enum"
            } else {
                "text"
            }
        };
        guesses.insert(header.clone(), guess);
    }
    guesses
}

/// The distinct values of each column guessed as `enum`, in first-seen
/// order, so a new table's choice list can be created from them.
pub fn enum_options(
    sheet: &ParsedSheet,
    guesses: &HashMap<String, &'static str>,
) -> HashMap<String, Vec<String>> {
    let mut options = HashMap::new();
    for (col, header) in sheet.headers.iter().enumerate() {
        if guesses.get(header) != Some(&"enum") {
            continue;
        }
        let mut values: Vec<String> = Vec::new();
        for row in &sheet.rows {
            let text = row[col].as_text();
            // "Stainless 316" and "stainless 316" are one choice
            if !text.is_empty()
                && !values
                    .iter()
                    .any(|v| v.to_lowercase() == text.to_lowercase())
            {
                values.push(text);
            }
        }
        options.insert(header.clone(), values);
    }
    options
}

fn is_bool_word(c: &CellValue) -> bool {
    matches!(c, CellValue::Text(s) if matches!(s.trim().to_lowercase().as_str(), "true" | "false" | "yes" | "no"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_numbers_have_no_decimal_point() {
        assert_eq!(format_number(1042.0), "1042");
        assert_eq!(format_number(2.5), "2.5");
    }

    #[test]
    fn cp1252_falls_back() {
        // "Müller" in Windows-1252
        assert_eq!(decode_text(b"M\xfcller"), "Müller");
        assert_eq!(decode_text("\u{feff}Name".as_bytes()), "Name");
    }
}
