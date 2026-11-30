//! Plan a published file response after the asset store has resolved its identity.

use super::{static_asset, static_range};
use std::borrow::Cow;

#[path = "generated_static_mime.rs"]
mod mime;

const MAX_EXACT_NODE_SIZE: u64 = (1_u64 << 53) - 1;
const MAX_JS_TIME_MS: u64 = 8_640_000_000_000_000;
const NO_STORE: &str = "no-store";
const IMMUTABLE: &str = "public, max-age=31536000, immutable";
const DEFAULT_CACHE: &str = "public, max-age=0";
const UNKNOWN_MIME: &str = "application/octet-stream";

/// Metadata for a regular file already resolved by the published asset store.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublishedFile<'a> {
    /// Store-owned path relative to the distribution root, not a request target.
    pub relative_path: &'a str,
    pub byte_count: u64,
    pub modified_ms: i64,
}

/// Default static response cache fields before the compression layer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StaticFileCache {
    pub cache_control: &'static str,
    pub cdn_cache_control: Option<&'static str>,
    pub surrogate_control: Option<&'static str>,
    pub vary: Option<&'static str>,
}

/// Representation metadata retained for successful and not-modified responses.
#[derive(Debug, Eq, PartialEq)]
pub struct StaticFileHeaders {
    pub etag: String,
    pub last_modified: String,
    pub accept_ranges: &'static str,
    pub cache: StaticFileCache,
    pub content_type: Option<&'static str>,
    pub content_length: Option<u64>,
    pub content_range: Option<StaticContentRange>,
}

/// Defer formatting the bounded range fields until the HTTP writer needs them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StaticContentRange {
    Partial {
        span: static_range::ByteSpan,
        full_length: u64,
    },
    Unsatisfied {
        full_length: u64,
    },
}

/// Send a file window, forward a current sender error, or continue dispatch.
#[derive(Debug, Eq, PartialEq)]
pub enum StaticFileDelivery {
    Continue,
    Send {
        status: u16,
        headers: StaticFileHeaders,
        read: Option<static_asset::FileRead>,
    },
    Forward {
        status: u16,
        content_range: Option<StaticContentRange>,
        headers: StaticFileHeaders,
    },
}

/// Refuse metadata outside the admitted sender range before emitting headers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StaticFileMetadataError {
    ByteCount,
    ModificationTime,
}

/// Apply the current callback policy over the published representation path.
pub fn cache_for_file(relative_path: &str) -> StaticFileCache {
    let name = relative_path.rsplit('/').next().unwrap_or_default();
    // html and the service worker override immutable asset caching at any depth
    if relative_path.ends_with(".html") || name == "service-worker.js" {
        return StaticFileCache {
            cache_control: NO_STORE,
            cdn_cache_control: Some(NO_STORE),
            surrogate_control: Some(NO_STORE),
            vary: Some("Host"),
        };
    }
    StaticFileCache {
        cache_control: if relative_path.split('/').next() == Some("assets") {
            IMMUTABLE
        } else {
            DEFAULT_CACHE
        },
        cdn_cache_control: None,
        surrogate_control: None,
        vary: None,
    }
}

/// Match the installed sender's final extension and default charset choices.
pub fn content_type_for_file(relative_path: &str) -> &'static str {
    let name = relative_path.rsplit('/').next().unwrap_or_default();
    // a leading dot without another dot and a final empty extension have no type
    let Some(dot) = name
        .rfind('.')
        .filter(|&dot| dot != 0 && dot + 1 < name.len())
    else {
        return UNKNOWN_MIME;
    };
    let key = &name[dot + 1..];
    // most published extensions are lower-case ASCII and need no allocation
    let key = if key
        .bytes()
        .all(|byte| byte.is_ascii() && !byte.is_ascii_uppercase())
    {
        Cow::Borrowed(key)
    } else if key.is_ascii() {
        Cow::Owned(key.to_ascii_lowercase())
    } else {
        // pinned JS Unicode data proves only Kelvin sign can lower to this ASCII table
        if !key
            .chars()
            .all(|character| character.is_ascii() || character == '\u{212a}')
        {
            return UNKNOWN_MIME;
        }
        Cow::Owned(key.replace('\u{212a}', "k").to_ascii_lowercase())
    };
    mime::STATIC_MIME
        .binary_search_by_key(&key.as_ref(), |(extension, _)| *extension)
        .map_or(UNKNOWN_MIME, |index| mime::STATIC_MIME[index].1)
}

/// Combine already opened metadata with ordinary freshness and range planning.
pub fn plan_published_file(
    file: PublishedFile<'_>,
    request: static_asset::StaticAssetRequest<'_>,
) -> Result<StaticFileDelivery, StaticFileMetadataError> {
    // other methods fall through the current static middleware
    if !matches!(request.method, "GET" | "HEAD") {
        return Ok(StaticFileDelivery::Continue);
    }
    if file.byte_count > MAX_EXACT_NODE_SIZE {
        return Err(StaticFileMetadataError::ByteCount);
    }
    if file.modified_ms.unsigned_abs() > MAX_JS_TIME_MS {
        return Err(StaticFileMetadataError::ModificationTime);
    }
    let etag = file_etag(file.byte_count, file.modified_ms);
    // send parses its emitted header, including V8's legacy short-year behavior
    let seconds = file.modified_ms.div_euclid(1_000);
    let date = civil_date(seconds.div_euclid(86_400));
    let entity = static_asset::StaticEntity {
        etag: Some(&etag),
        last_modified_ms: parsed_emitted_date(seconds, date.0),
    };
    let plan = static_asset::plan_asset(
        static_asset::StaticAsset {
            original_status: 200,
            length: file.byte_count,
            accepts_ranges: true,
            entity,
        },
        request,
    );
    let headers = StaticFileHeaders {
        etag,
        last_modified: format_http_date(seconds, date),
        accept_ranges: "bytes",
        cache: cache_for_file(file.relative_path),
        content_type: None,
        content_length: None,
        content_range: None,
    };
    let (status, content_length, content_range, read) = match plan {
        static_asset::AssetPlan::NotModified => (304, None, None, None),
        static_asset::AssetPlan::FailedPrecondition => {
            return Ok(StaticFileDelivery::Forward {
                status: 412,
                content_range: None,
                headers,
            });
        }
        static_asset::AssetPlan::UnsatisfiableRange => {
            return Ok(StaticFileDelivery::Forward {
                status: 416,
                content_range: Some(StaticContentRange::Unsatisfied {
                    full_length: file.byte_count,
                }),
                headers,
            });
        }
        static_asset::AssetPlan::Send {
            status,
            content_length,
            content_range,
            read,
        } => (
            status,
            Some(content_length),
            content_range.map(|span| StaticContentRange::Partial {
                span,
                full_length: file.byte_count,
            }),
            read,
        ),
    };
    Ok(StaticFileDelivery::Send {
        status,
        headers: StaticFileHeaders {
            content_type: (status != 304).then(|| content_type_for_file(file.relative_path)),
            content_length,
            content_range,
            ..headers
        },
        read,
    })
}

/// Produce the sender's weak stat tag with JavaScript's signed hexadecimal.
fn file_etag(size: u64, modified_ms: i64) -> String {
    let sign = if modified_ms < 0 { "-" } else { "" };
    format!("W/\"{size:x}-{sign}{:x}\"", modified_ms.unsigned_abs())
}

/// Invert Gregorian epoch days using a March-based 400-year cycle.
fn civil_date(days: i64) -> (i64, usize, i64) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_from_march + 2) / 5 + 1;
    let month = (month_from_march + 2).rem_euclid(12);
    let year = era * 400 + year_of_era + i64::from(month < 2);
    (year, month as usize, day)
}

/// Interpret the exact emitted form as the installed sender's Date.parse does.
fn parsed_emitted_date(seconds: i64, year: i64) -> Option<i64> {
    // negative emitted years are rejected by V8's legacy named-date parser
    let shift = match year {
        i64::MIN..=-1 => return None,
        0..=49 => 2_000,
        50..=99 => 1_900,
        _ => return Some(seconds * 1_000),
    };
    // these year shifts preserve leap status within the affected year
    let leap_years_before = |value: i64| {
        let prior = value - 1;
        prior.div_euclid(4) - prior.div_euclid(100) + prior.div_euclid(400)
    };
    let days = 365 * shift + leap_years_before(year + shift) - leap_years_before(year);
    Some((seconds + days * 86_400) * 1_000)
}

/// Format the emitted JavaScript Date.toUTCString wire value in UTC.
fn format_http_date(seconds: i64, (year, month, day): (i64, usize, i64)) -> String {
    const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = seconds.div_euclid(86_400);
    let clock = seconds.rem_euclid(86_400);
    let weekday = WEEKDAYS[(days + 4).rem_euclid(7) as usize];
    let sign = if year < 0 { "-" } else { "" };
    format!(
        "{weekday}, {day:02} {} {sign}{:04} {:02}:{:02}:{:02} GMT",
        MONTHS[month],
        year.unsigned_abs(),
        clock / 3_600,
        clock / 60 % 60,
        clock % 60
    )
}
