use super::*;
use ospi_school_window::{OffsetSource, Zone};
use sports_provider_shape::Kind;
use std::cell::Cell;

const URL: &str = "https://statsapi.mlb.com/api/v1/schedule?endDate=2026-06-30&sportId=1&startDate=2026-05-30&teamId=136";
const CAPS: DecodeLimits = DecodeLimits {
    received_bytes: 64,
    text_bytes: 64,
};

#[test]
// reject a bad status without invoking the body or parser
fn non_ok_precedes_read() {
    let result = response(
        URL,
        Ok(HttpResponse {
            status: 304,
            read: |_| -> Result<&[u8], BodyError> { panic!("body read") },
        }),
        CAPS,
        |_| -> Result<(), ParseError> { panic!("parser called") },
    );
    assert_eq!(
        result,
        Ok(Outcome::Failure(format!(
            "Error: Sports schedule request failed 304: {URL}"
        )))
    );
}

#[test]
// keep UTF-8 repair and multiple leading markers detached from JSON syntax
fn parser_observes_fetch_utf8_repair() {
    let calls = Cell::new(0);
    let input = b"\xef\xbb\xbf\xef\xbb\xbf{\"name\":\"\xff\"}";
    let result = response(
        URL,
        Ok(HttpResponse {
            status: 206,
            read: |limit| {
                assert_eq!(limit, CAPS.received_bytes);
                assert_eq!(calls.replace(1), 0);
                Ok(input)
            },
        }),
        CAPS,
        |body| {
            assert_eq!(calls.replace(2), 1);
            assert_eq!(body, "{\"name\":\"\u{fffd}\"}");
            Ok(42)
        },
    );
    assert_eq!(result, Ok(Outcome::Value(42)));
    assert_eq!(calls.get(), 2);
}

#[test]
// report oversized input and repair expansion as local failures
fn limits_do_not_reach_the_parser() {
    let oversize = response(
        URL,
        Ok(HttpResponse {
            status: 200,
            read: |_| Ok([b'x'; CAPS.received_bytes + 1]),
        }),
        CAPS,
        |_| -> Result<(), ParseError> { panic!("parser called") },
    );
    assert_eq!(oversize, Err(Error::Text(DecodeError::ReceivedLimit)));
    let expanded = response(
        URL,
        Ok(HttpResponse {
            status: 200,
            read: |_| Ok([0xff]),
        }),
        DecodeLimits {
            text_bytes: 2,
            ..CAPS
        },
        |_| -> Result<(), ParseError> { panic!("parser called") },
    );
    assert_eq!(expanded, Err(Error::Text(DecodeError::TextLimit)));
}

#[test]
// keep parser and reader unavailability distinct from provider errors
fn operations_preserve_local_boundaries() {
    let capped = response(
        URL,
        Ok(HttpResponse {
            status: 200,
            read: |_| -> Result<&[u8], BodyError> { Err(BodyError::Limit) },
        }),
        CAPS,
        |_| -> Result<(), ParseError> { panic!("parser called") },
    );
    assert_eq!(capped, Err(Error::BodyLimit));
    let parse = response(
        URL,
        Ok(HttpResponse {
            status: 200,
            read: |_| Ok(b"{}"),
        }),
        CAPS,
        |_| Err::<(), _>(ParseError::Local(Error::ParserUnavailable)),
    );
    assert_eq!(parse, Err(Error::ParserUnavailable));
}

// represent only the small valid trees needed by the integration fixture
struct View(Kind<'static>);

impl Json for View {
    type Node = ();

    // expose the fixture's one root
    fn kind(&self, _: ()) -> Kind<'_> {
        self.0
    }

    // no fixture object contains fields
    fn field(&self, _: (), _: &str) -> Option<()> {
        None
    }

    // the fixture does not return arrays
    fn array_len(&self, _: ()) -> Option<usize> {
        None
    }

    // no element can be requested from the fixture's roots
    fn array_item(&self, _: (), _: usize) -> Option<()> {
        None
    }
}

struct Documents;

impl JsonParser for Documents {
    type View<'a> = View;

    // admit only the explicitly declared decoded root fixtures
    fn parse<'a>(&'a self, text: &'a str) -> Result<Parsed<View>, ParseError> {
        match text {
            "{}" => Ok(Parsed {
                view: View(Kind::Object),
                root: (),
            }),
            "null" => Ok(Parsed {
                view: View(Kind::Null),
                root: (),
            }),
            _ => Err(ParseError::Local(Error::ParserUnavailable)),
        }
    }
}

struct ZoneUnneeded;

impl OffsetSource for ZoneUnneeded {
    // these no-event fixtures must never resolve a time
    fn offset_seconds(&self, _: &str, _: i64) -> Option<i32> {
        panic!("timezone lookup for empty body projection");
    }
}

impl Lookup for ZoneUnneeded {
    // these root fixtures cannot request named zones
    fn named_zone<'a>(&self, _: &'a str) -> Result<Option<Zone<'a>>, sports_provider_iso::Error> {
        panic!("named timezone lookup for empty body projection");
    }
}

#[test]
// carry real projection failures through the provider's existing reply kind
fn routes_decoded_document_to_the_selected_provider() {
    let window = Window {
        from_date: "2026-05-30",
        to_date: "2026-06-30",
        from_year: 2026,
        to_year: 2026,
        from_ms: 0,
        to_ms: 10,
    };
    let reply_for = |key, bytes: &'static [u8]| {
        project(
            Request {
                key,
                url: URL,
                now_ms: 0,
                window,
            },
            Ok(HttpResponse {
                status: 200,
                read: |_| Ok(bytes),
            }),
            &Documents,
            &ZoneUnneeded,
            Limits {
                text: CAPS,
                shape: shape::Limits {
                    records: 8,
                    coercion: js_json_text::Limits {
                        bytes: 256,
                        depth: 8,
                        visits: 64,
                    },
                },
            },
        )
        .unwrap()
    };
    assert!(
        matches!(reply_for(Key::Mlb, b"\xef\xbb\xbf{}"), Reply::Mlb(games) if games.is_empty())
    );
    assert!(matches!(reply_for(Key::Mlb, b"null"), Reply::Failed(cause)
        if cause == "TypeError: Cannot read properties of null (reading 'dates')"));
    let espn = Key::Espn {
        team: sports_schedule::Team::Nfl,
        year: 2026,
    };
    assert!(
        matches!(reply_for(espn, b"null"), Reply::Espn { games, partial_failure: Some(cause) }
        if games.is_empty() && cause == "TypeError: Cannot read properties of null (reading 'events')")
    );
}
