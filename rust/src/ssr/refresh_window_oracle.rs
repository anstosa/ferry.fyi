//! Exercise canonical Pacific refresh windows on inert epoch inputs.

#![forbid(unsafe_code)]
#![allow(dead_code)]

// use the same canonical routing module as the unified source graph
#[path = "../contract/ssr_routing_source.rs"]
pub mod contract;

mod canonical_resolver;
mod document_admission;
mod document_cache;
mod document_cache_fill;
mod pacific_projection;
mod query_policy;
mod refresh_window;
mod route_match;
mod snapshot_generation;
mod snapshot_identity;

use document_cache_fill::RefreshWindowClass;
use refresh_window::resolve_pacific_refresh_window;
use std::io::{self, BufRead, BufWriter, Write};

/// return the external refresh-window class spelling
const fn classification(value: RefreshWindowClass) -> &'static str {
    match value {
        RefreshWindowClass::Morning0300 => "03:00",
        RefreshWindowClass::Afternoon1500 => "15:00",
    }
}

/// resolve and serialize one bounded epoch fixture
fn observe(line: &str) -> String {
    let epoch_millis = line.parse::<i64>().expect("epoch milliseconds");
    let window = resolve_pacific_refresh_window(epoch_millis).expect("reviewed epoch range");
    format!(
        "{line}\t{}\t{}\t{}\t{}",
        classification(window.cache_window.classification),
        window.cache_window.id,
        window.start_millis,
        window.end_millis,
    )
}

/// emit one observation for every epoch input
fn main() -> io::Result<()> {
    let mut output = BufWriter::new(io::stdout().lock());
    // preserve fixture order across the bounded differential
    for line in io::stdin().lock().lines() {
        writeln!(output, "{}", observe(&line?))?;
    }
    output.flush()
}
