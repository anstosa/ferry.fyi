//! Exercise the Rust compression header planner on inert differential inputs.

#![forbid(unsafe_code)]

pub mod static_compression_policy;

use static_compression_policy::{
    CompressionBody, CompressionOutcome, CompressionRoute, StaticCompressionRequest,
    plan_static_compression,
};
use std::io::{self, BufRead, BufWriter, Write};

/// decode absent and explicit-empty markers
fn optional(value: &str) -> Option<&str> {
    match value {
        "-" => None,
        "~" => Some(""),
        _ => Some(value),
    }
}

/// encode absent and explicit-empty headers
fn field(value: Option<&str>) -> &str {
    match value {
        None => "-",
        Some("") => "~",
        Some(value) => value,
    }
}

/// run one fixture through the planner
fn observe(line: &str) -> String {
    let fields: Vec<_> = line.split('\t').collect();
    let &[
        id,
        route,
        method,
        content_type,
        cache,
        vary,
        length,
        encoding,
        accept,
        body,
        body_len,
    ] = fields.as_slice()
    else {
        panic!("unexpected static compression input shape");
    };
    let request = StaticCompressionRequest {
        route: match route {
            "redirect" => CompressionRoute::IndexRedirect,
            "middleware" => CompressionRoute::Middleware,
            _ => panic!("unexpected route"),
        },
        method,
        content_type: optional(content_type),
        cache_control: optional(cache),
        vary: optional(vary),
        content_length: optional(length),
        content_encoding: optional(encoding),
        accept_encoding: optional(accept),
        body: match body {
            "end" => CompressionBody::Buffered(body_len.parse().expect("body length")),
            "stream" => CompressionBody::Streaming,
            _ => panic!("unexpected body mode"),
        },
    };
    let plan = plan_static_compression(request);
    let codec = match plan.outcome {
        CompressionOutcome::Compressed(codec) => codec.as_str(),
        _ => "-",
    };
    format!(
        "{id}\t{codec}\t{}\t{}\t{}",
        field(plan.vary.as_deref()),
        field(plan.content_encoding.as_deref()),
        field(plan.content_length.as_deref())
    )
}

/// emit observations without binding a socket
fn main() -> io::Result<()> {
    let mut output = BufWriter::new(io::stdout().lock());
    // accept only deterministic fixture rows on standard input
    for line in io::stdin().lock().lines() {
        writeln!(output, "{}", observe(&line?))?;
    }
    output.flush()
}
