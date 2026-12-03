//! Bounded stdin bridge for offline policy vectors; not a server.

mod http_compression;

use http_compression::{Coding, Response, select};
use std::io::{self, BufWriter, Read, Write};

const LIMIT: u64 = 4 * 1024 * 1024;

// map the zlib encoder to the existing http coding name
fn byte_name(coding: Option<Coding>) -> &'static str {
    match coding {
        Some(Coding::Brotli) => "br",
        Some(Coding::Gzip) => "gzip",
        Some(Coding::Zlib) => "deflate",
        None => "-",
    }
}

// preserve fixture whitespace without taking any network input
fn main() -> io::Result<()> {
    let mut input = String::new();
    io::stdin().take(LIMIT + 1).read_to_string(&mut input)?;
    // refuse oversized or missing framed input
    if input.len() as u64 > LIMIT || !input.ends_with('\0') {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut fields = input.split_terminator('\0');
    let mut out = BufWriter::new(io::stdout().lock());
    // emit a new encoder and vary bit for each complete row
    while let Some(accept) = fields.next() {
        let [
            Some(length),
            Some(estimate),
            Some(kind),
            Some(method),
            Some(encoding),
            Some(cache),
        ] = std::array::from_fn(|_| fields.next())
        else {
            return Err(io::ErrorKind::InvalidData.into());
        };
        let content_length = if length.is_empty() {
            None
        } else {
            Some(length.parse().map_err(io::Error::other)?)
        };
        let response = Response {
            compressible: kind == "compressible",
            content_length,
            estimated_end_chunk_length: if estimate.is_empty() {
                None
            } else {
                Some(estimate.parse().map_err(io::Error::other)?)
            },
            head: method == "HEAD",
            content_encoding: Some(encoding),
            cache_control: Some(cache),
        };
        let decision = select(&response, Some(accept));
        writeln!(
            out,
            "{}:{}",
            byte_name(decision.coding),
            u8::from(decision.vary_accept_encoding)
        )?;
    }
    out.flush()
}
