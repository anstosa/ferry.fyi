//! Bounded fixture bridge for canonical stat and raw date selection.

mod static_asset_validators;

use static_asset_validators::{DateInput, OutsideStatScope, generate, prepare_date};
use std::io::{self, BufWriter, Read, Write};

const LIMIT: u64 = 4 * 1024 * 1024;

// emit only the validator values or the explicit hold reason
fn stat(out: &mut impl Write, size: &str, mtime: &str) -> io::Result<()> {
    let size = size.parse().map_err(io::Error::other)?;
    let mtime = mtime.parse().map_err(io::Error::other)?;
    match generate(size, mtime) {
        Ok(metadata) => write!(
            out,
            "stat\0{}\0{}\0{}\0",
            metadata.etag, metadata.last_modified, metadata.conditional_millis,
        ),
        Err(OutsideStatScope::Size) => write!(out, "size-hold\0\0\0\0"),
        Err(OutsideStatScope::Mtime) => write!(out, "mtime-hold\0\0\0\0"),
    }
}

// retain the missing, parsed and unverified date states distinctly
fn date(out: &mut impl Write, raw: &str) -> io::Result<()> {
    match prepare_date(Some(raw)) {
        DateInput::Missing => write!(out, "missing\0\0\0\0"),
        DateInput::Parsed(ms) => write!(out, "date\0{ms}\0\0\0"),
        DateInput::Unverified => write!(out, "date-hold\0\0\0\0"),
    }
}

// accept only the offline fixture framing
fn main() -> io::Result<()> {
    let mut input = String::new();
    io::stdin().take(LIMIT + 1).read_to_string(&mut input)?;
    // reject a truncated or oversized fixture before selecting any record
    if input.len() as u64 > LIMIT || !input.ends_with('\0') {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut fields = input.split_terminator('\0');
    let mut out = BufWriter::new(io::stdout().lock());
    // process each bounded case without filesystem or HTTP requests
    while let Some(kind) = fields.next() {
        let [Some(first), Some(second)] = std::array::from_fn(|_| fields.next()) else {
            return Err(io::ErrorKind::InvalidData.into());
        };
        match kind {
            "stat" => stat(&mut out, first, second)?,
            "date" => date(&mut out, first)?,
            _ => return Err(io::ErrorKind::InvalidData.into()),
        }
    }
    out.flush()
}
