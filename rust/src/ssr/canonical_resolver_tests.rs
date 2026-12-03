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
    CanonicalAdPlacementBinding, CanonicalResolverError, CanonicalResolverOptions,
    CanonicalTerminalRow, CanonicalTerminalStore, StatefulCanonicalResolution,
    resolve_public_ssr_canonical,
};
use route_match::ParsedPublicUrl;
use std::future::{Future, ready};
use std::task::{Context, Poll, Waker};

#[derive(Clone)]
struct Store {
    calls: usize,
    result: Result<Vec<CanonicalTerminalRow>, &'static str>,
}

impl CanonicalTerminalStore for Store {
    type Error = &'static str;

    /// return one inert terminal collection result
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
    // fixture futures are ready on their first poll
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

/// construct one platform-parsed URL projection
fn url<'a>(hostname: &'a str, pathname: &'a str, raw_search: &'a str) -> ParsedPublicUrl<'a> {
    ParsedPublicUrl {
        hostname,
        pathname,
        raw_search,
    }
}

/// construct one keyed live terminal row
fn terminal(key: &str, id: &str, mates: &[&str]) -> CanonicalTerminalRow {
    CanonicalTerminalRow {
        key: key.to_owned(),
        id: id.to_owned(),
        mate_ids: mates.iter().map(|mate| (*mate).to_owned()).collect(),
    }
}

/// pure-only terminal resolution never reads the injected store
#[test]
fn pure_only_returns_before_terminal_state() {
    let mut store = Store {
        calls: 0,
        result: Err("unavailable"),
    };
    let resolution = block_on(resolve_public_ssr_canonical(
        url("ferry.fyi", "/clinton", "?date=2026-11-23"),
        CanonicalResolverOptions { pure_only: true },
        &mut store,
    ))
    .expect("pure resolution");
    assert_eq!(store.calls, 0);
    let StatefulCanonicalResolution::Eligible {
        ad_placement_binding,
        matched,
    } = resolution
    else {
        panic!("expected eligible resolution");
    };
    assert_eq!(ad_placement_binding, None);
    assert_eq!(matched.query.query_key().0, "date=2026-11-23");
}

/// multi-mate routes redirect through the first current mate and retained query
#[test]
fn redirects_multi_mate_routes_before_ad_binding() {
    let mut store = Store {
        calls: 0,
        result: Ok(vec![terminal("7", "7", &["3", "4"])]),
    };
    let resolution = block_on(resolve_public_ssr_canonical(
        url("ferry.fyi", "/seattle", "?date=2026-11-23&token=drop"),
        CanonicalResolverOptions::default(),
        &mut store,
    ))
    .expect("stateful resolution");
    assert_eq!(store.calls, 1);
    assert!(matches!(
        resolution,
        StatefulCanonicalResolution::Redirect { redirect_to, .. }
            if redirect_to == "/seattle/bainbridge?date=2026-11-23"
    ));
}

/// admitted terminal routes bind the live object direction
#[test]
fn binds_live_terminal_and_mate_ids() {
    let mut store = Store {
        calls: 0,
        result: Ok(vec![terminal("7", "live_7", &["3", "4"])]),
    };
    let resolution = block_on(resolve_public_ssr_canonical(
        url("ferry.fyi", "/seattle/bainbridge/fare", ""),
        CanonicalResolverOptions::default(),
        &mut store,
    ))
    .expect("stateful resolution");
    let StatefulCanonicalResolution::Eligible {
        ad_placement_binding:
            Some(CanonicalAdPlacementBinding {
                placement_key,
                route_identity,
            }),
        ..
    } = resolution
    else {
        panic!("expected ad-bound resolution");
    };
    assert_eq!(placement_key, "fare--live_7--3");
    assert_eq!(
        route_identity.departure_terminal_id.as_deref(),
        Some("live_7")
    );
    assert_eq!(route_identity.arrival_terminal_id.as_deref(), Some("3"));
}

/// missing records and store failures remain distinct
#[test]
fn distinguishes_transient_and_store_failures() {
    let mut missing = Store {
        calls: 0,
        result: Ok(Vec::new()),
    };
    assert_eq!(
        block_on(resolve_public_ssr_canonical(
            url("ferry.fyi", "/clinton", ""),
            CanonicalResolverOptions::default(),
            &mut missing,
        )),
        Err(CanonicalResolverError::TransientRoute)
    );
    let mut failed = Store {
        calls: 0,
        result: Err("unavailable"),
    };
    assert_eq!(
        block_on(resolve_public_ssr_canonical(
            url("ferry.fyi", "/clinton", ""),
            CanonicalResolverOptions::default(),
            &mut failed,
        )),
        Err(CanonicalResolverError::Store("unavailable"))
    );
}

/// non-ad route families do not require a current mate
#[test]
fn permits_zero_mate_non_ad_routes() {
    let mut store = Store {
        calls: 0,
        result: Ok(vec![terminal("5", "5", &[])]),
    };
    let resolution = block_on(resolve_public_ssr_canonical(
        url("ferry.fyi", "/clinton/map", ""),
        CanonicalResolverOptions::default(),
        &mut store,
    ))
    .expect("stateful resolution");
    assert!(matches!(
        resolution,
        StatefulCanonicalResolution::Eligible {
            ad_placement_binding: None,
            ..
        }
    ));
}
