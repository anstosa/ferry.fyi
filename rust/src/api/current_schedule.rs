//! current schedule route input and response decisions over a typed schedule port

use crate::contract::{HttpMethod, Schedule};

/// one validated ferry service date supplied by the wsf clock boundary
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CurrentServiceDate<'a>(&'a str);

impl<'a> CurrentServiceDate<'a> {
    /// validate the exact yyyy-mm-dd service date spelling
    pub fn new(value: &'a str) -> Option<Self> {
        let bytes = value.as_bytes();
        // require the fixed transport shape before calendar checks
        if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
            return None;
        }
        // require ascii decimal positions
        for index in [0, 1, 2, 3, 5, 6, 8, 9] {
            if !bytes[index].is_ascii_digit() {
                return None;
            }
        }
        let year = decimal(bytes[0], bytes[1]) * 100 + decimal(bytes[2], bytes[3]);
        let month = decimal(bytes[5], bytes[6]);
        let day = decimal(bytes[8], bytes[9]);
        // reject dates outside the gregorian month bounds
        if month == 0 || month > 12 || day == 0 || day > days_in_month(year, month) {
            return None;
        }
        Some(Self(value))
    }

    /// return the service date passed to the public schedule port
    pub const fn as_str(self) -> &'a str {
        self.0
    }
}

/// exact current-route input passed to the public schedule service
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CurrentScheduleRequest<'a> {
    pub arriving_id: &'a str,
    pub date: CurrentServiceDate<'a>,
    pub departing_id: &'a str,
}

impl<'a> CurrentScheduleRequest<'a> {
    /// bind two express route segments to the current ferry service day
    pub fn from_route(
        departing_id: &'a str,
        arriving_id: &'a str,
        date: CurrentServiceDate<'a>,
    ) -> Option<Self> {
        // express cannot produce empty named segments
        if departing_id.is_empty() || arriving_id.is_empty() {
            return None;
        }
        Some(Self {
            arriving_id,
            date,
            departing_id,
        })
    }
}

/// one explicit dated-route segment with no invented iso validation
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ExplicitScheduleDate<'a>(&'a str);

impl<'a> ExplicitScheduleDate<'a> {
    /// preserve any non-empty date spelling admitted by the current route
    pub const fn new(value: &'a str) -> Option<Self> {
        // express cannot produce an empty named segment
        if value.is_empty() {
            return None;
        }
        Some(Self(value))
    }

    /// return the unchanged explicit path value
    pub const fn as_str(self) -> &'a str {
        self.0
    }
}

/// exact dated-route input passed to the public schedule service
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DatedScheduleRequest<'a> {
    pub arriving_id: &'a str,
    pub date: ExplicitScheduleDate<'a>,
    pub departing_id: &'a str,
}

impl<'a> DatedScheduleRequest<'a> {
    /// bind all three express route segments without reinterpretation
    pub const fn from_route(
        departing_id: &'a str,
        arriving_id: &'a str,
        date: ExplicitScheduleDate<'a>,
    ) -> Option<Self> {
        // express cannot produce empty named segments
        if departing_id.is_empty() || arriving_id.is_empty() {
            return None;
        }
        Some(Self {
            arriving_id,
            date,
            departing_id,
        })
    }
}

/// exact result union returned by the public schedule service
#[derive(Clone, Debug, PartialEq)]
pub enum PublicScheduleResult {
    Available { schedule: Schedule, timestamp: f64 },
    NotFound,
    Refreshing,
    Warming,
}

/// completed service result or one private rejected read
#[derive(Clone, Debug, PartialEq)]
pub enum ScheduleReadOutcome {
    Completed(PublicScheduleResult),
    Failed,
}

/// exact non-success response bodies owned by the ordinary api boundary
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScheduleErrorBody {
    InternalError,
    Refreshing,
    ResourceNotFound,
    Warming,
}

impl ScheduleErrorBody {
    /// return the exact current json field value
    pub const fn value(self) -> &'static str {
        match self {
            Self::InternalError => "internal_error",
            Self::Refreshing => "refreshing",
            Self::ResourceNotFound => "resource_not_found",
            Self::Warming => "warming",
        }
    }

    /// distinguish error-code bodies from availability-status bodies
    pub const fn field(self) -> &'static str {
        match self {
            Self::Refreshing | Self::Warming => "status",
            Self::InternalError | Self::ResourceNotFound => "error",
        }
    }
}

/// handler-adjacent ordinary api metadata
///
/// the transport retains serialization, etag, cors, security, telemetry, and rate ownership
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ScheduleResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// current schedule handler decision over a canonical generated schedule type
#[derive(Clone, Debug, PartialEq)]
pub enum ScheduleResponse {
    Available {
        metadata: ScheduleResponseMetadata,
        schedule: Schedule,
        timestamp: f64,
    },
    Error {
        body: ScheduleErrorBody,
        metadata: ScheduleResponseMetadata,
    },
}

impl ScheduleResponse {
    /// return response metadata without inspecting the schedule body
    pub const fn metadata(&self) -> &ScheduleResponseMetadata {
        match self {
            Self::Available { metadata, .. } | Self::Error { metadata, .. } => metadata,
        }
    }

    /// preserve implicit head while retaining semantic response metadata
    pub const fn emits_body(&self, method: HttpMethod) -> bool {
        !matches!(method, HttpMethod::Head)
    }
}

/// map one public schedule read to exact current route outcomes
pub fn handle_current_schedule(outcome: ScheduleReadOutcome) -> ScheduleResponse {
    handle_schedule_read(outcome)
}

/// map one dated public schedule read to the shared route outcomes
pub fn handle_dated_schedule(outcome: ScheduleReadOutcome) -> ScheduleResponse {
    handle_schedule_read(outcome)
}

/// retain one outcome mapping for current and explicitly dated routes
fn handle_schedule_read(outcome: ScheduleReadOutcome) -> ScheduleResponse {
    match outcome {
        ScheduleReadOutcome::Completed(PublicScheduleResult::Available {
            schedule,
            timestamp,
        }) => ScheduleResponse::Available {
            metadata: schedule_response_metadata(200),
            schedule,
            timestamp,
        },
        ScheduleReadOutcome::Completed(PublicScheduleResult::Refreshing) => {
            ScheduleResponse::Error {
                body: ScheduleErrorBody::Refreshing,
                metadata: schedule_response_metadata(503),
            }
        }
        ScheduleReadOutcome::Completed(PublicScheduleResult::Warming) => ScheduleResponse::Error {
            body: ScheduleErrorBody::Warming,
            metadata: schedule_response_metadata(503),
        },
        ScheduleReadOutcome::Completed(PublicScheduleResult::NotFound) => ScheduleResponse::Error {
            body: ScheduleErrorBody::ResourceNotFound,
            metadata: schedule_response_metadata(404),
        },
        ScheduleReadOutcome::Failed => ScheduleResponse::Error {
            body: ScheduleErrorBody::InternalError,
            metadata: schedule_response_metadata(500),
        },
    }
}

/// bind ordinary live-api response metadata
pub(crate) const fn schedule_response_metadata(status: u16) -> ScheduleResponseMetadata {
    ScheduleResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        // ordinary api errors disallow indexing while success retains no override
        x_robots_tag: if status >= 400 {
            Some("noindex, noarchive")
        } else {
            None
        },
    }
}

/// decode two ascii decimal digits
const fn decimal(tens: u8, ones: u8) -> u16 {
    (tens - b'0') as u16 * 10 + (ones - b'0') as u16
}

/// return the gregorian month length
const fn days_in_month(year: u16, month: u16) -> u16 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// detect a gregorian leap year
const fn is_leap_year(year: u16) -> bool {
    year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
}

#[cfg(test)]
mod tests {
    use super::*;

    // build one minimal schedule through the generated canonical contract
    fn schedule_fixture() -> Schedule {
        Schedule {
            date: "2026-07-15".into(),
            key: "7-8".into(),
            valid_range: None,
            slots: Vec::new(),
            terminal_id: "7".into(),
            mate_id: "8".into(),
            source_updated_at: None,
        }
    }

    // prove the current default date is strict and calendar-aware
    #[test]
    fn validates_current_service_dates() {
        assert_eq!(
            CurrentServiceDate::new("2026-07-15").map(CurrentServiceDate::as_str),
            Some("2026-07-15")
        );
        assert!(CurrentServiceDate::new("2026-02-29").is_none());
        assert!(CurrentServiceDate::new("2024-02-29").is_some());
        assert!(CurrentServiceDate::new("2026-7-15").is_none());
    }

    // prove route segments retain exact spelling and current date default
    #[test]
    fn binds_current_route_inputs() {
        let date = CurrentServiceDate::new("2026-07-15").expect("valid fixture date");
        let request =
            CurrentScheduleRequest::from_route("7", "8", date).expect("non-empty route segments");
        assert_eq!(request.departing_id, "7");
        assert_eq!(request.arriving_id, "8");
        assert_eq!(request.date.as_str(), "2026-07-15");
        assert!(CurrentScheduleRequest::from_route("", "8", date).is_none());
    }

    // prove explicit route dates remain unvalidated and unchanged
    #[test]
    fn binds_dated_route_inputs() {
        let date = ExplicitScheduleDate::new("not-a-date")
            .expect("current route accepts any non-empty explicit date segment");
        let request =
            DatedScheduleRequest::from_route("7", "8", date).expect("non-empty route segments");
        assert_eq!(request.departing_id, "7");
        assert_eq!(request.arriving_id, "8");
        assert_eq!(request.date.as_str(), "not-a-date");
        assert!(ExplicitScheduleDate::new("").is_none());
    }

    // prove every service discriminator maps to the current status contract
    #[test]
    fn maps_service_outcomes() {
        let available = handle_current_schedule(ScheduleReadOutcome::Completed(
            PublicScheduleResult::Available {
                schedule: schedule_fixture(),
                timestamp: 42.0,
            },
        ));
        assert_eq!(available.metadata().status, 200);
        assert!(available.emits_body(HttpMethod::Get));
        assert!(!available.emits_body(HttpMethod::Head));
        let cases = [
            (
                PublicScheduleResult::Refreshing,
                503,
                ScheduleErrorBody::Refreshing,
            ),
            (
                PublicScheduleResult::Warming,
                503,
                ScheduleErrorBody::Warming,
            ),
            (
                PublicScheduleResult::NotFound,
                404,
                ScheduleErrorBody::ResourceNotFound,
            ),
        ];
        // verify each current service result
        for (result, status, expected_body) in cases {
            let response = handle_current_schedule(ScheduleReadOutcome::Completed(result));
            let ScheduleResponse::Error { body, metadata } = response else {
                panic!("expected schedule error response");
            };
            assert_eq!(metadata.status, status);
            assert_eq!(metadata.cache_control, "no-store");
            assert_eq!(metadata.x_robots_tag, Some("noindex, noarchive"));
            assert_eq!(body, expected_body);
            assert!(matches!(body.field(), "status" | "error"));
            assert!(!body.value().is_empty());
        }
        let failed = handle_current_schedule(ScheduleReadOutcome::Failed);
        let ScheduleResponse::Error { body, metadata } = failed else {
            panic!("expected failed read response");
        };
        assert_eq!(metadata.status, 500);
        assert_eq!(body, ScheduleErrorBody::InternalError);
        let dated = handle_dated_schedule(ScheduleReadOutcome::Completed(
            PublicScheduleResult::Warming,
        ));
        assert_eq!(dated.metadata().status, 503);
    }
}
