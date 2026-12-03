#![allow(dead_code)]

// the standalone root mounts the canonical generated ad contract
#[allow(unused_imports)]
#[path = "../contract/source_graph.rs"]
mod contract;

mod document_cache;
mod protocol;
mod query_policy;
mod route_match;
mod snapshot_fixed_routes;
mod snapshot_identity;
mod snapshot_json;

use document_cache::HostProfile;
use route_match::{ROUTES, RouteDefinition};
use snapshot_fixed_routes::{FixedEditorial, produce_fixed_route_snapshot};
use std::io::{self, Read, Write};

const NULL_STRING: u32 = u32::MAX;

/// read one complete big-endian fixture stream without retaining hidden state.
struct FixtureReader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> FixtureReader<'a> {
    /// create a cursor over one complete fixture stream.
    const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    /// read one byte from the current fixture record.
    fn byte(&mut self) -> Result<u8, &'static str> {
        let byte = *self
            .bytes
            .get(self.offset)
            .ok_or("truncated fixture byte")?;
        self.offset += 1;
        Ok(byte)
    }

    /// read one unsigned big-endian fixture integer.
    fn u32(&mut self) -> Result<u32, &'static str> {
        let bytes = self.take(4)?;
        Ok(u32::from_be_bytes(
            bytes.try_into().map_err(|_| "invalid fixture u32")?,
        ))
    }

    /// read one signed big-endian fixed clock.
    fn i64(&mut self) -> Result<i64, &'static str> {
        let bytes = self.take(8)?;
        Ok(i64::from_be_bytes(
            bytes.try_into().map_err(|_| "invalid fixture i64")?,
        ))
    }

    /// read one required length-prefixed UTF-8 string.
    fn string(&mut self) -> Result<String, &'static str> {
        let length = usize::try_from(self.u32()?).map_err(|_| "invalid fixture length")?;
        let bytes = self.take(length)?;
        String::from_utf8(bytes.to_vec()).map_err(|_| "invalid fixture UTF-8")
    }

    /// read one nullable length-prefixed UTF-8 string.
    fn nullable_string(&mut self) -> Result<Option<String>, &'static str> {
        let length = self.u32()?;
        // the all-ones length is the sole null sentinel
        if length == NULL_STRING {
            return Ok(None);
        }
        let length = usize::try_from(length).map_err(|_| "invalid fixture length")?;
        let bytes = self.take(length)?;
        String::from_utf8(bytes.to_vec())
            .map(Some)
            .map_err(|_| "invalid fixture UTF-8")
    }

    /// borrow one exact byte span and advance the cursor.
    fn take(&mut self, length: usize) -> Result<&'a [u8], &'static str> {
        let end = self
            .offset
            .checked_add(length)
            .ok_or("fixture length overflow")?;
        let bytes = self
            .bytes
            .get(self.offset..end)
            .ok_or("truncated fixture payload")?;
        self.offset = end;
        Ok(bytes)
    }

    /// report whether every fixture byte was consumed.
    fn finished(&self) -> bool {
        self.offset == self.bytes.len()
    }
}

/// select one generated canonical route without accepting aliases.
fn route(id: &str) -> Result<&'static RouteDefinition, &'static str> {
    ROUTES
        .iter()
        .find(|route| route.id == id)
        .ok_or("missing generated route")
}

/// append one opaque length-prefixed snapshot result.
fn write_frame(output: &mut Vec<u8>, payload: &[u8]) -> Result<(), &'static str> {
    let length = u32::try_from(payload.len()).map_err(|_| "snapshot frame too large")?;
    output.extend_from_slice(&length.to_be_bytes());
    output.extend_from_slice(payload);
    Ok(())
}

/// produce every named fixture through the public fixed-route API.
fn run(input: &[u8]) -> Result<Vec<u8>, &'static str> {
    let mut reader = FixtureReader::new(input);
    let count = reader.u32()?;
    let mut output = Vec::new();
    // preserve the caller's explicit fixture order
    for _ in 0..count {
        let kind = reader.byte()?;
        let host = match reader.byte()? {
            b'F' => HostProfile::FerryFyi,
            b'H' => HostProfile::HowManyBoatsToday,
            _ => return Err("unsupported fixture host"),
        };
        let fixed_clock_millis = reader.i64()?;
        let content_revision = reader.string()?;
        let published_at = reader.nullable_string()?;
        let version = reader.string()?;
        let route_id = match kind {
            b'A' => "about",
            b'D' => "data-sources",
            b'E' => "terms",
            b'F' => "forecasting",
            b'I' => "install",
            b'N' => "unknown-public-path",
            b'P' => "privacy",
            b'S' => "support",
            b'T' => "tickets",
            b'U' => "supporter",
            _ => return Err("unsupported fixture route"),
        };
        let editorial = match kind {
            b'N' => None,
            _ => Some(FixedEditorial {
                content_revision: &content_revision,
                published_at: published_at.as_deref(),
                version: &version,
            }),
        };
        let route = route(route_id)?;
        let snapshot = produce_fixed_route_snapshot(route, host, fixed_clock_millis, editorial)
            .map_err(|_| "fixed snapshot production failed")?;
        write_frame(&mut output, snapshot.snapshot_json())?;
    }
    // trailing bytes cannot silently become another fixture dialect
    if !reader.finished() {
        return Err("trailing fixture bytes");
    }
    Ok(output)
}

/// read fixtures from stdin and write only framed snapshot bytes to stdout.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = Vec::new();
    io::stdin().read_to_end(&mut input)?;
    let output = run(&input).map_err(io::Error::other)?;
    io::stdout().write_all(&output)?;
    Ok(())
}
