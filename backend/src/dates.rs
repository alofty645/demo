//! Calendar dates for `date` columns. Values are stored as `YYYY-MM-DD` text.
//!
//! Input is read leniently so spreadsheets import cleanly: ISO dates (with or
//! without a time, which is dropped), day-first `D/M/YYYY` or `D.M.YYYY`, and
//! `D Mon YYYY` / `D-Mon-YYYY`.

use chrono::{Datelike, NaiveDate};

/// A date from text, or None if it isn't one.
pub fn parse_date(s: &str) -> Option<NaiveDate> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    // ISO, maybe followed by a time ("2027-01-31T09:00:00Z", "2027-01-31 09:00")
    if s.len() >= 10 && s.is_char_boundary(10) {
        let (head, rest) = s.split_at(10);
        if rest.is_empty() || rest.starts_with('T') || rest.starts_with(' ') {
            if let Ok(d) = NaiveDate::parse_from_str(head, "%Y-%m-%d") {
                return Some(d);
            }
        }
    }
    for fmt in [
        "%d/%m/%Y", "%d.%m.%Y", "%d %b %Y", "%d-%b-%Y", "%d %B %Y", "%Y/%m/%d",
    ] {
        if let Ok(d) = NaiveDate::parse_from_str(s, fmt) {
            if (1900..=2200).contains(&d.year()) {
                return Some(d);
            }
        }
    }
    None
}

/// The stored form of a date.
pub fn format_date(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_common_spellings() {
        let want = NaiveDate::from_ymd_opt(2027, 3, 4).unwrap();
        for s in [
            "2027-03-04",
            "2027-03-04T10:00:00Z",
            "2027-03-04 10:00:00",
            "4/3/2027",
            "04/03/2027",
            "4.3.2027",
            "4 Mar 2027",
            "4-Mar-2027",
            "4 March 2027",
            "2027/03/04",
        ] {
            assert_eq!(parse_date(s), Some(want), "{s}");
        }
        for s in ["", "soon", "2027-13-01", "31/02/2027", "12345"] {
            assert_eq!(parse_date(s), None, "{s}");
        }
    }
}
