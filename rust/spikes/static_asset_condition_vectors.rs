//! Offline bridge for prepared or raw validator and variation vectors.

mod static_asset_conditions;
pub mod static_asset_validators;

use static_asset_conditions::{
    AssetInputs, AssetPlan, AvailableSidecars, Coding, Conditions, DateField, DateValue,
    FullDelivery, Precompressed, RangeValidator, SourceDelivery, StaticPlan, Validators,
    plan_with_conditions,
};
use std::io::{self, BufWriter, Read, Write};

const LIMIT: u64 = 4 * 1024 * 1024;

// report the chosen source mode without reading asset bytes
fn source_name(delivery: SourceDelivery) -> &'static str {
    match delivery {
        SourceDelivery::Head => "head",
        SourceDelivery::Identity => "identity",
        SourceDelivery::Encode(Coding::Brotli) => "encode-br",
        SourceDelivery::Encode(Coding::Gzip) => "encode-gzip",
        SourceDelivery::Encode(Coding::Zlib) => "encode-deflate",
    }
}

// preserve the distinct whole-sidecar type in the fixture output
fn full_name(delivery: FullDelivery) -> &'static str {
    match delivery {
        FullDelivery::Source(source) => source_name(source),
        FullDelivery::WholeSidecar(Precompressed::Brotli) => "sidecar-br",
        FullDelivery::WholeSidecar(Precompressed::Gzip) => "sidecar-gzip",
    }
}

// encode a body plan and any replacement vary field as separate fields
fn emit(out: &mut impl Write, delivery: StaticPlan<'_>) -> io::Result<()> {
    let (asset, set_vary) = match delivery {
        StaticPlan::PreconditionFailed => return write!(out, "412\0unchanged\0\0"),
        StaticPlan::UnverifiedDate(field) => {
            let field = match field {
                DateField::IfUnmodifiedSince => "if-unmodified-since",
                DateField::IfModifiedSince => "if-modified-since",
                DateField::IfRange => "if-range",
                DateField::LastModified => "last-modified",
            };
            return write!(out, "hold:{field}\0unchanged\0\0");
        }
        StaticPlan::Delivery { asset, set_vary } => (asset, set_vary),
    };
    match asset {
        AssetPlan::OutsideSafeLength => write!(out, "outside\0")?,
        AssetPlan::NotModified => write!(out, "304\0")?,
        AssetPlan::Unsatisfiable { source_length } => write!(out, "416:{source_length}\0")?,
        AssetPlan::Full { delivery, .. } => write!(out, "200:{}\0", full_name(delivery))?,
        AssetPlan::Partial { span, delivery, .. } => {
            let (start, end) = span.bounds();
            write!(out, "206:{start}:{end}:{}\0", source_name(delivery))?;
        }
    }
    // report action and contents separately so empty remains distinguishable
    match set_vary {
        Some(value) => write!(out, "set\0{value}\0"),
        None => write!(out, "unchanged\0\0"),
    }
}

// convert the fixture's prepared decimal date rather than parsing a wire date
fn date(value: &str) -> io::Result<Option<i64>> {
    (!value.is_empty())
        .then(|| value.parse().map_err(io::Error::other))
        .transpose()
}

// choose raw bytes or previously observed timestamps before entering the planner
fn date_value(value: &str, raw: bool) -> io::Result<DateValue<'_>> {
    Ok(if raw {
        DateValue::Raw(value)
    } else {
        DateValue::Prepared(date(value)?)
    })
}

// run only bounded scenario records supplied on stdin
fn main() -> io::Result<()> {
    let mut args = std::env::args().skip(1);
    let raw_dates = match args.next().as_deref() {
        None => false,
        Some("--raw-dates") if args.next().is_none() => true,
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    };
    let mut input = String::new();
    io::stdin().take(LIMIT + 1).read_to_string(&mut input)?;
    // require a complete fixture stream under the bound
    if input.len() as u64 > LIMIT || !input.ends_with('\0') {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut fields = input.split_terminator('\0');
    let mut out = BufWriter::new(io::stdout().lock());
    // the exact source and status assumptions come from the static fixture
    while let Some(range) = fields.next() {
        let [
            Some(head),
            Some(compressible),
            Some(accept),
            Some(response_cache),
            Some(etag),
            Some(last),
            Some(if_match),
            Some(unmodified),
            Some(if_none_match),
            Some(modified),
            Some(if_range),
            Some(range_date),
            Some(request_cache),
            Some(vary_present),
            Some(vary),
        ] = std::array::from_fn(|_| fields.next())
        else {
            return Err(io::ErrorKind::InvalidData.into());
        };
        let asset = AssetInputs {
            source_length: 4096,
            range: (!range.is_empty()).then_some(range),
            if_range_fresh: false,
            not_modified: true,
            head: head == "1",
            compressible: compressible == "1",
            accept_encoding: Some(accept),
            cache_control: Some(response_cache),
            available_sidecars: AvailableSidecars {
                gzip: true,
                brotli: true,
            },
        };
        let request = Conditions {
            if_match: Some(if_match),
            if_unmodified_since: date_value(unmodified, raw_dates)?,
            if_none_match: Some(if_none_match),
            if_modified_since: date_value(modified, raw_dates)?,
            if_range: if raw_dates {
                RangeValidator::Raw(if_range)
            } else {
                RangeValidator::Prepared {
                    header: if_range,
                    date_ms: date(range_date)?,
                }
            },
            request_cache_control: Some(request_cache),
        };
        let source = Validators {
            etag: Some(etag),
            last_modified: date_value(last, raw_dates)?,
        };
        let delivery = plan_with_conditions(
            asset,
            &request,
            &source,
            (vary_present == "1").then_some(vary),
        );
        emit(&mut out, delivery)?;
    }
    out.flush()
}
