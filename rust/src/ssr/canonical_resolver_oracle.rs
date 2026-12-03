//! Exercise stateful Rust canonical resolution on inert terminal collections.

#![forbid(unsafe_code)]
#![allow(dead_code)]

// use the same canonical routing module as the unified source graph
#[path = "../contract/ssr_routing_source.rs"]
pub mod contract;

mod canonical_resolver;
mod document_cache;
mod query_policy;
mod route_match;
mod snapshot_identity;

use canonical_resolver::{
    CanonicalResolverError, CanonicalResolverOptions, CanonicalTerminalRow, CanonicalTerminalStore,
    StatefulCanonicalResolution, resolve_public_ssr_canonical,
};
use route_match::{ParsedPublicUrl, PublicRouteMatch};
use snapshot_identity::RouteKind;
use std::future::{Future, ready};
use std::io::{self, BufRead, BufWriter, Write};
use std::task::{Context, Poll, Waker};

#[derive(Clone)]
struct Store {
    calls: usize,
    result: Result<Vec<CanonicalTerminalRow>, &'static str>,
}

impl CanonicalTerminalStore for Store {
    type Error = &'static str;

    /// return one inert store result
    fn load_terminals(
        &mut self,
    ) -> impl Future<Output = Result<Vec<CanonicalTerminalRow>, Self::Error>> {
        self.calls += 1;
        ready(self.result.clone())
    }
}

/// poll one fixture future without an executor dependency
fn block_on<F: Future>(future: F) -> F::Output {
    let mut context = Context::from_waker(Waker::noop());
    let mut future = std::pin::pin!(future);
    // fixture futures settle on their first poll
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

/// decode one compact keyed terminal collection
fn terminals(value: &str) -> Result<Vec<CanonicalTerminalRow>, &'static str> {
    // preserve the explicit injected store failure
    if value == "!" {
        return Err("store-error");
    }
    // an empty record settles successfully
    if value == "-" {
        return Ok(Vec::new());
    }
    let mut terminals = Vec::new();
    // preserve record and mate order from each compact row
    for row in value.split('|') {
        let mut fields = row.split(':');
        let key = fields.next().expect("terminal key");
        let id = fields.next().expect("terminal id");
        let mates = fields.next().expect("terminal mates");
        assert_eq!(fields.next(), None);
        terminals.push(CanonicalTerminalRow {
            key: key.to_owned(),
            id: id.to_owned(),
            // treat absent mates and an empty array alike
            mate_ids: if matches!(mates, "" | "~") {
                Vec::new()
            } else {
                mates.split(',').map(str::to_owned).collect()
            },
        });
    }
    Ok(terminals)
}

/// encode one optional compact output field
fn field(value: Option<&str>) -> &str {
    value.filter(|value| !value.is_empty()).unwrap_or("-")
}

/// return the canonical route-kind spelling
const fn route_kind(kind: RouteKind) -> &'static str {
    match kind {
        RouteKind::Static => "static",
        RouteKind::Dynamic => "dynamic",
        RouteKind::Private => "private",
        RouteKind::Redirect => "redirect",
        RouteKind::NotFound => "not-found",
    }
}

/// serialize fields consumed by admission and cache identity
fn output(
    id: &str,
    reads: usize,
    classification: &str,
    matched: Option<&PublicRouteMatch>,
    redirect_to: Option<&str>,
    ad: Option<&canonical_resolver::CanonicalAdPlacementBinding>,
) -> String {
    let route_id = matched.map(|matched| matched.route.id);
    let kind = matched.map(|matched| route_kind(matched.route.kind));
    let canonical_path = matched.map(|matched| matched.canonical_path.as_str());
    let route_path = matched.map(|matched| matched.route_path.as_str());
    let terminal_slug = matched.and_then(|matched| matched.params.terminal_slug.as_deref());
    let mate_slug = matched.and_then(|matched| matched.params.mate_slug.as_deref());
    let query = matched.map(|matched| matched.query.query_key().0);
    [
        id.to_owned(),
        classification.to_owned(),
        reads.to_string(),
        field(route_id).to_owned(),
        field(kind).to_owned(),
        field(canonical_path).to_owned(),
        field(route_path).to_owned(),
        field(terminal_slug).to_owned(),
        field(mate_slug).to_owned(),
        field(query).to_owned(),
        field(redirect_to).to_owned(),
        field(ad.map(|binding| binding.placement_key.as_str())).to_owned(),
        field(ad.and_then(|binding| binding.route_identity.arrival_terminal_id.as_deref()))
            .to_owned(),
        field(ad.and_then(|binding| binding.route_identity.departure_terminal_id.as_deref()))
            .to_owned(),
        field(ad.map(|binding| binding.route_identity.canonical_path.as_str())).to_owned(),
        field(ad.map(|binding| binding.route_identity.route_id)).to_owned(),
    ]
    .join("\t")
}

/// resolve and serialize one differential fixture row
fn observe(line: &str) -> String {
    let fields: Vec<_> = line.split('\t').collect();
    let &[id, hostname, pathname, search, pure_only, store_fixture] = fields.as_slice() else {
        panic!("unexpected canonical resolver input shape");
    };
    let mut store = Store {
        calls: 0,
        result: terminals(store_fixture),
    };
    let resolution = block_on(resolve_public_ssr_canonical(
        ParsedPublicUrl {
            hostname,
            pathname,
            // decode the fixture's empty-search sentinel
            raw_search: if search == "-" { "" } else { search },
        },
        CanonicalResolverOptions {
            pure_only: pure_only == "yes",
        },
        &mut store,
    ));
    match resolution {
        Ok(StatefulCanonicalResolution::Eligible {
            ad_placement_binding,
            matched,
        }) => output(
            id,
            store.calls,
            "eligible",
            Some(&matched),
            None,
            ad_placement_binding.as_ref(),
        ),
        Ok(StatefulCanonicalResolution::Private(matched)) => {
            output(id, store.calls, "private", Some(&matched), None, None)
        }
        Ok(StatefulCanonicalResolution::Redirect {
            matched,
            redirect_to,
        }) => output(
            id,
            store.calls,
            "redirect",
            Some(&matched),
            Some(&redirect_to),
            None,
        ),
        Ok(StatefulCanonicalResolution::Unknown) => {
            output(id, store.calls, "unknown", None, None, None)
        }
        Err(CanonicalResolverError::TransientRoute) => {
            format!("{id}\ttransient-route\t{}", store.calls)
        }
        Err(CanonicalResolverError::Store(_)) => {
            format!("{id}\tstore-error\t{}", store.calls)
        }
        Err(CanonicalResolverError::InvalidAdPlacementDirection) => {
            format!("{id}\tinvalid-ad\t{}", store.calls)
        }
    }
}

/// emit one observation per inert input row
fn main() -> io::Result<()> {
    let mut output = BufWriter::new(io::stdout().lock());
    // process fixtures in deterministic source order
    for line in io::stdin().lock().lines() {
        writeln!(output, "{}", observe(&line?))?;
    }
    output.flush()
}
