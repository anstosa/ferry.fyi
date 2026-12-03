//! Admit a sports response into the decoded JSON boundary without making a request.

pub use html_ingress_utf8::DecodeLimits;
use html_ingress_utf8::{DecodeError, HtmlByteSource, decode};
use sports_provider_iso::Lookup;
use sports_provider_shape::{self as shape, Json};
use sports_schedule::{Key, Reply, Window};

pub struct HttpResponse<B> {
    pub status: u16,
    pub read: B,
}

#[derive(Debug, Eq, PartialEq)]
pub enum BodyError {
    Read(String),
    Limit,
}

#[derive(Debug, Eq, PartialEq)]
pub enum ParseError {
    Syntax(String),
    Local(Error),
}

#[derive(Debug, Eq, PartialEq)]
pub enum Error {
    BodyLimit,
    Text(DecodeError),
    Shape(shape::Error),
    ParserUnavailable,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Outcome<T> {
    Value(T),
    Failure(String),
}

// guard status and body limits before handing any text to the parser
pub fn response<T, B, C>(
    url: &str,
    fetched: Result<HttpResponse<B>, String>,
    limits: DecodeLimits,
    parse: impl FnOnce(&str) -> Result<T, ParseError>,
) -> Result<Outcome<T>, Error>
where
    B: FnOnce(usize) -> Result<C, BodyError>,
    C: AsRef<[u8]>,
{
    let HttpResponse { status, read } = match fetched {
        Ok(response) => response,
        Err(cause) => return Ok(Outcome::Failure(cause)),
    };
    // use the native response ok range, not a successful body as a status signal
    if !(200..=299).contains(&status) {
        return Ok(Outcome::Failure(format!(
            "Error: Sports schedule request failed {status}: {url}"
        )));
    }
    let bytes = match read(limits.received_bytes) {
        Ok(bytes) => bytes,
        Err(BodyError::Read(cause)) => return Ok(Outcome::Failure(cause)),
        Err(BodyError::Limit) => return Err(Error::BodyLimit),
    };
    // the pinned node json and text methods share the same utf8 byte decoder
    let text =
        decode(bytes.as_ref(), HtmlByteSource::FetchBodyText, limits).map_err(Error::Text)?;
    match parse(&text) {
        Ok(value) => Ok(Outcome::Value(value)),
        Err(ParseError::Syntax(cause)) => Ok(Outcome::Failure(cause)),
        Err(ParseError::Local(error)) => Err(error),
    }
}

// lend a decoded view and its root to the native provider shape projection
pub struct Parsed<J: Json> {
    pub view: J,
    pub root: J::Node,
}

pub trait JsonParser {
    type View<'a>: Json
    where
        Self: 'a;

    // keep parser failure distinct from a local adapter failure
    fn parse<'a>(&'a self, text: &'a str) -> Result<Parsed<Self::View<'a>>, ParseError>;
}

pub struct Request<'a> {
    pub key: Key,
    pub url: &'a str,
    pub now_ms: i64,
    pub window: Window<'a>,
}

pub struct Limits {
    pub text: DecodeLimits,
    pub shape: shape::Limits,
}

// choose the exact provider shape for one admitted response
pub fn project<B, C>(
    request: Request<'_>,
    fetched: Result<HttpResponse<B>, String>,
    parser: &impl JsonParser,
    zone: &impl Lookup,
    limits: Limits,
) -> Result<Reply, Error>
where
    B: FnOnce(usize) -> Result<C, BodyError>,
    C: AsRef<[u8]>,
{
    let outcome = response(request.url, fetched, limits.text, |text| {
        let Parsed { view: json, root } = parser.parse(text)?;
        let result = match request.key {
            Key::Mlb => shape::mlb(&json, root, zone, request.now_ms, limits.shape),
            Key::Espn { .. } => shape::espn(
                &json,
                root,
                zone,
                request.now_ms,
                request.window,
                limits.shape,
            ),
        };
        result.map_err(|error| ParseError::Local(Error::Shape(error)))
    })?;
    Ok(match outcome {
        Outcome::Value(reply) => reply,
        Outcome::Failure(cause) => Reply::Failed(cause),
    })
}

#[cfg(test)]
#[path = "sports_provider_wire_tests.rs"]
mod tests;
