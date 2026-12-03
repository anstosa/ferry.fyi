//! Compares only classified dates and separately locks deferred V8 inputs.

use super::http_date::{DateDecodeError, HeaderDate, format_last_modified, parse_header_date};

/// Decodes the same exact wire-date values used by the installed sender fixtures.
pub fn fixture_millis(marker: &str) -> Option<i64> {
    const FIXED_MS: i64 = 1_445_412_480_000;
    let emitted = match marker {
        "PREV" => format_last_modified(FIXED_MS - 1_000),
        "NOW" => format_last_modified(FIXED_MS),
        "NEXT" => format_last_modified(FIXED_MS + 1_000),
        _ => None,
    };
    let raw = match marker {
        "INVALID" | "BAD-DATE" => Some("2015-10-21T25:00:00Z"),
        _ => emitted.as_deref(),
    };
    parse_header_date(raw)
        .resolve(|_| None)
        .expect("fixture is explicit UTC or invalid")
}

/// Exercises actual date values, known local offsets, and explicit compatibility refusals.
pub fn run() {
    // test the current typed seam without reading the host timezone database
    for line in include_str!("http_date_cases.tsv").lines() {
        let fields: Vec<_> = line.split('\t').collect();
        let [id, class, raw, _timezone, minutes] = fields.as_slice() else {
            panic!("invalid date fixture");
        };
        // emitted dates are compared to Node's exact Date.toUTCString output
        if *class == "emit" {
            let formatted = format_last_modified(raw.parse().expect("fixture millis"));
            println!("{id}\t{}", formatted.as_deref().unwrap_or("invalid"));
            continue;
        }
        let raw = match *raw {
            "ABSENT" => None,
            "EMPTY" => Some(""),
            "SPACE" => Some(" \t\u{feff}"),
            raw => Some(raw),
        };
        let date = parse_header_date(raw);
        let offset = minutes.parse::<i64>().ok();
        let value = date.resolve(|naive| offset.map(|minutes| naive - minutes * 60_000));
        match *class {
            "comparable" => {
                // zone-less forms must use the prepared wall time, not a UTC fallback
                assert_eq!(
                    matches!(date, HeaderDate::LocalWallTime { .. }),
                    offset.is_some(),
                    "{id}"
                );
                let millis = value.expect("classified fixture without time context");
                println!(
                    "{id}\t{}",
                    millis.map_or_else(|| "invalid".to_owned(), |millis| millis.to_string())
                );
            }
            "deferred-accepted" | "deferred-invalid" => {
                assert_eq!(value, Err(DateDecodeError::Unclassified), "{id}");
                println!("{id}\tdeferred");
            }
            _ => panic!("invalid date scope"),
        }
    }
}
