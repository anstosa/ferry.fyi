//! Offline vector bridge for the static asset delivery spike.

mod static_asset_delivery;

use static_asset_delivery::{
    AssetInputs, AssetPlan, AvailableSidecars, Coding, FullDelivery, Precompressed, SourceDelivery,
    plan,
};
use std::io::{self, BufWriter, Read, Write};

const LIMIT: u64 = 4 * 1024 * 1024;

// report only the prepared body source, not encoded bytes
fn source_name(source: SourceDelivery) -> &'static str {
    match source {
        SourceDelivery::Head => "head",
        SourceDelivery::Identity => "identity",
        SourceDelivery::Encode(Coding::Brotli) => "encode-br",
        SourceDelivery::Encode(Coding::Gzip) => "encode-gzip",
        SourceDelivery::Encode(Coding::Zlib) => "encode-deflate",
    }
}

// pick a whole-sidecar label only for the full-delivery type
fn full_name(delivery: FullDelivery) -> &'static str {
    match delivery {
        FullDelivery::Source(source) => source_name(source),
        FullDelivery::WholeSidecar(Precompressed::Brotli) => "sidecar-br",
        FullDelivery::WholeSidecar(Precompressed::Gzip) => "sidecar-gzip",
    }
}

// keep every vector in the same compact output shape
fn emit(out: &mut impl Write, choice: AssetPlan) -> io::Result<()> {
    match choice {
        AssetPlan::OutsideSafeLength => writeln!(out, "outside"),
        AssetPlan::NotModified => writeln!(out, "304"),
        AssetPlan::Unsatisfiable { source_length } => writeln!(out, "416:{source_length}"),
        AssetPlan::Full {
            source_length,
            delivery,
            vary_accept_encoding,
        } => writeln!(
            out,
            "200:{source_length}:{}:{}",
            full_name(delivery),
            u8::from(vary_accept_encoding),
        ),
        AssetPlan::Partial {
            source_length,
            span,
            delivery,
            vary_accept_encoding,
        } => {
            let (start, end) = span.bounds();
            writeln!(
                out,
                "206:{source_length}:{start}:{end}:{}:{}",
                source_name(delivery),
                u8::from(vary_accept_encoding),
            )
        }
    }
}

// accept only bounded framed test inputs on stdin
fn main() -> io::Result<()> {
    let mut input = String::new();
    io::stdin().take(LIMIT + 1).read_to_string(&mut input)?;
    // reject an unbounded or incomplete test stream
    if input.len() as u64 > LIMIT || !input.ends_with('\0') {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut fields = input.split_terminator('\0');
    let mut out = BufWriter::new(io::stdout().lock());
    // build typed facts without inspecting actual filesystem objects
    while let Some(length) = fields.next() {
        let [
            Some(range),
            Some(fresh),
            Some(conditional),
            Some(method),
            Some(compressible),
            Some(accept),
            Some(cache),
            Some(gzip),
            Some(brotli),
        ] = std::array::from_fn(|_| fields.next())
        else {
            return Err(io::ErrorKind::InvalidData.into());
        };
        let facts = AssetInputs {
            source_length: length.parse().map_err(io::Error::other)?,
            range: Some(range),
            if_range_fresh: fresh == "1",
            not_modified: conditional == "1",
            head: method == "HEAD",
            compressible: compressible == "1",
            accept_encoding: Some(accept),
            cache_control: Some(cache),
            available_sidecars: AvailableSidecars {
                gzip: gzip == "1",
                brotli: brotli == "1",
            },
        };
        emit(&mut out, plan(&facts))?;
    }
    out.flush()
}
