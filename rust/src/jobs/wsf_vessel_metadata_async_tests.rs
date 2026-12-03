use std::{
    future::Future,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::jobs::{
    wsf_camera_refresh_async::tests::{Fixture, Node, Parser, Transport, TransportScript},
    wsf_job_json_provider::WsfJobJsonProvider,
    wsf_json_provider::WsfJsonHeaderFailure,
    wsf_short_refresh_json::WsfOptionalNullable,
};

/// Drive one immediate synthetic request graph without a production executor.
fn ready<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    match future.as_mut().poll(&mut context) {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("fixture request unexpectedly pending"),
    }
}

/// Queue one actual WSF cache-flush string for the shared JSON projector.
fn flush(parser: &mut Parser, marker: &str) {
    let mut json = Fixture::default();
    let root = json.string(marker);
    parser.push(json, root);
}

/// Build the required fields of one decoded WSF verbose-vessel row.
fn vessel_row(json: &mut Fixture, id: i64, name: &str, speed: f64) -> Node {
    let class_id = json.number(2.0);
    let class = json.object(vec![("ClassID", class_id)]);
    let mut fields = vec![
        ("Class", class),
        ("VesselID", json.number(id as f64)),
        ("VesselAbbrev", json.string("VES")),
        ("VesselName", json.string(name)),
        ("Beam", json.string("80")),
        ("Length", json.string("300")),
        ("Status", json.number(1.0)),
        ("RegDeckSpace", json.number(90.0)),
        ("TallDeckSpace", json.number(30.0)),
        ("SpeedInKnots", json.number(speed)),
        ("ADAInfo", json.string("Fixture ADA")),
    ];
    // all required provider flags have their exact JSON boolean type
    for key in [
        "ADAAccessible",
        "CarDeckRestroom",
        "Elevator",
        "MainCabinGalley",
        "MainCabinRestroom",
        "PublicWifi",
    ] {
        fields.push((key, json.bool(key == "ADAAccessible")));
    }
    json.object(fields)
}

/// Queue real decoded verbose rows in provider order.
fn verbose(parser: &mut Parser, records: &[(i64, &str, f64)]) {
    let mut json = Fixture::default();
    let rows = records
        .iter()
        .map(|(id, name, speed)| vessel_row(&mut json, *id, name, *speed))
        .collect();
    let root = json.array(rows);
    parser.push(json, root);
}

/// Verify physical endpoint order, source cache gate and actual same-object metadata updates.
#[test]
fn source_metadata_refresh_updates_shared_vessel_cache_without_replacing_identity() {
    let mut common = WsfJobJsonProvider::new();
    let mut transport = Transport::default();
    let mut parser = Parser::default();
    flush(&mut parser, "/Date(100000-0700)/");
    verbose(&mut parser, &[(74, "Chimacum", 17.0), (1, "First", 15.0)]);
    flush(&mut parser, "/Date(100000-0700)/");
    flush(&mut parser, "/Date(101000-0700)/");
    verbose(&mut parser, &[(74, "Chimacum updated", 18.0)]);
    let mut cache = WsfVesselModelCache::new();
    let mut state = WsfVesselMetadataState::new();
    let client = WsfJobJsonAsyncClient::new(&mut common, &mut transport, &mut parser);
    let provider = WsfVesselMetadataProvider::new(
        &client,
        "fixture-key",
        WsfJsonTimeout::from_number(10_000.0),
    );
    let first = ready(refresh_wsf_vessel_metadata_async(
        &mut state, &provider, &mut cache,
    ))
    .expect("metadata");
    assert_eq!(
        first.result,
        WsfVesselMetadataResult::Refreshed {
            cached_vessels: 2,
            created_vessels: 2,
            received_vessels: 2,
            updated_vessels: 0
        }
    );
    assert!(first.flush_unavailable.is_none() && first.verbose_unavailable.is_none());
    let identity = cache.get("74").expect("Chimacum");
    let previous = identity.publication();
    assert!(previous.metadata.has_wifi);
    assert_eq!(previous.metadata.vehicle_capacity, 120.0);
    assert_eq!(previous.status.speed, WsfOptionalNullable::Value(17.0));
    let skipped = ready(refresh_wsf_vessel_metadata_async(
        &mut state, &provider, &mut cache,
    ))
    .expect("unchanged");
    assert_eq!(skipped.result, WsfVesselMetadataResult::SkippedUnchanged);
    let next = ready(refresh_wsf_vessel_metadata_async(
        &mut state, &provider, &mut cache,
    ))
    .expect("update");
    assert_eq!(
        next.result,
        WsfVesselMetadataResult::Refreshed {
            cached_vessels: 2,
            created_vessels: 0,
            received_vessels: 1,
            updated_vessels: 1
        }
    );
    assert!(identity.same_object(&cache.get("74").expect("unchanged cache identity")));
    assert_eq!(previous.metadata.name, "Chimacum");
    assert_eq!(identity.publication().metadata.name, "Chimacum updated");
    assert_eq!(
        identity.publication().status.speed,
        WsfOptionalNullable::Value(18.0)
    );
    assert_eq!(
        state.last_flush().expect("published").epoch_seconds(),
        101.0
    );
    assert_eq!(
        transport
            .urls
            .iter()
            .map(|url| url.contains("vesselverbose"))
            .collect::<Vec<_>>(),
        [false, true, false, false, true]
    );
    let ids = cache
        .ordered_handles()
        .iter()
        .map(WsfVesselHandle::id)
        .collect::<Vec<_>>();
    println!(
        "TRACE [\"vessel-metadata-composition\",[{:?},{:?},{},{},{}]]",
        ids,
        identity.publication().metadata.name,
        identity.publication().metadata.has_wifi,
        identity.publication().metadata.vehicle_capacity,
        state.last_flush().expect("marker").epoch_seconds()
    );
}

/// Retain upstream fallback evidence and leave the successful marker stale for no-data responses.
#[test]
fn metadata_fallback_and_empty_verbose_preserve_source_guards() {
    let mut common = WsfJobJsonProvider::new();
    let mut transport = Transport::default();
    transport.scripts.extend([
        TransportScript::Timeout,
        TransportScript::Success,
        TransportScript::Success,
        TransportScript::Success,
        TransportScript::Success,
        TransportScript::Timeout,
    ]);
    let mut parser = Parser::default();
    verbose(&mut parser, &[]);
    flush(&mut parser, "/Date(100000-0700)/");
    let mut json = Fixture::default();
    let root = json.null();
    parser.push(json, root);
    flush(&mut parser, "/Date(101000-0700)/");
    let mut cache = WsfVesselModelCache::new();
    let mut state = WsfVesselMetadataState::new();
    let client = WsfJobJsonAsyncClient::new(&mut common, &mut transport, &mut parser);
    let provider =
        WsfVesselMetadataProvider::new(&client, "fixture-key", WsfJsonTimeout::from_number(100.0));
    let first = ready(refresh_wsf_vessel_metadata_async(
        &mut state, &provider, &mut cache,
    ))
    .expect("fallback");
    assert_eq!(first.result, WsfVesselMetadataResult::SkippedNoData);
    assert!(matches!(
        first.flush_unavailable,
        Some(WsfJobJsonAsyncSourceFailure::Header(
            WsfJsonHeaderFailure::Timeout
        ))
    ));
    assert!(first.verbose_unavailable.is_none());
    let second = ready(refresh_wsf_vessel_metadata_async(
        &mut state, &provider, &mut cache,
    ))
    .expect("null");
    assert_eq!(second.result, WsfVesselMetadataResult::SkippedNoData);
    assert!(second.flush_unavailable.is_none() && second.verbose_unavailable.is_none());
    let third = ready(refresh_wsf_vessel_metadata_async(
        &mut state, &provider, &mut cache,
    ))
    .expect("verbose timeout");
    assert_eq!(third.result, WsfVesselMetadataResult::SkippedNoData);
    assert!(matches!(
        third.verbose_unavailable,
        Some(WsfJobJsonAsyncSourceFailure::Header(
            WsfJsonHeaderFailure::Timeout
        ))
    ));
    assert_eq!(state.last_flush(), None);
    assert!(cache.is_empty());
}

/// Binary64 marker equality retains the source's huge finite/Infinity behavior without integer truncation.
#[test]
fn metadata_marker_preserves_source_binary64_range() {
    let marker = format!("/Date({}-0700)/", "9".repeat(400));
    let mut common = WsfJobJsonProvider::new();
    let mut transport = Transport::default();
    let mut parser = Parser::default();
    flush(&mut parser, &marker);
    verbose(&mut parser, &[(1, "First", 10.0)]);
    flush(&mut parser, &marker);
    let mut cache = WsfVesselModelCache::new();
    let mut state = WsfVesselMetadataState::new();
    let client = WsfJobJsonAsyncClient::new(&mut common, &mut transport, &mut parser);
    let provider =
        WsfVesselMetadataProvider::new(&client, "fixture-key", WsfJsonTimeout::from_number(100.0));
    ready(refresh_wsf_vessel_metadata_async(
        &mut state, &provider, &mut cache,
    ))
    .expect("large marker");
    assert_eq!(
        state.last_flush().expect("marker").epoch_seconds(),
        f64::INFINITY
    );
    assert_eq!(
        ready(refresh_wsf_vessel_metadata_async(
            &mut state, &provider, &mut cache
        ))
        .expect("skip")
        .result,
        WsfVesselMetadataResult::SkippedUnchanged
    );
    assert_eq!(transport.urls.len(), 3);
}
