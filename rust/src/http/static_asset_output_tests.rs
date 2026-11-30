use super::*;
use crate::http::{
    buffered_response_writer::tests::{Event, Sink},
    cache::CachePolicy,
    freshness::Freshness,
    static_asset::{StaticAssetRequest, StaticConditions},
    static_asset_lookup::{
        AssetStat, OriginalAssetTarget, PublishedAssetStore, lookup_published_asset,
    },
};

struct Store;

impl PublishedAssetStore for Store {
    type File = u8;
    type Error = ();

    /// use known fixture metadata without opening a file.
    fn stat_published(&mut self, relative: &str) -> Result<AssetStat<u8>, ()> {
        assert_eq!(relative, "assets/example.css");
        Ok(AssetStat::File {
            byte_count: 2048,
            modified_ms: 1_750_000_000_000,
            source: 7,
        })
    }
}

impl StaticAssetSink<u8> for Sink {
    /// retain only the inert selected source and read-window observation.
    fn end_file(&mut self, source: u8, read: FileRead) -> Result<(), ()> {
        self.events
            .push(Event::File(source, read.offset, read.count));
        Ok(())
    }
}

/// select a normal published asset through the actual existing store boundary.
fn asset<'a>(
    method: &'a str,
    range: Option<&'a str>,
    freshness: Freshness<'a>,
) -> AssetLookup<u8, ()> {
    lookup_published_asset(
        "/assets/example.css",
        OriginalAssetTarget {
            pathname: "/assets/example.css",
            search: None,
            fragment: None,
        },
        StaticAssetRequest {
            method,
            range,
            if_range: None,
            if_range_date_ms: None,
            conditions: StaticConditions {
                freshness,
                ..Default::default()
            },
        },
        &mut Store,
    )
}

/// deliver the full previously selected file window without making a second lookup.
#[test]
fn full_asset_transfers_bound_source_and_metadata() {
    let mut sink = Sink::default();
    let output = asset("GET", None, Freshness::default())
        .write(CachePolicy::RouteOwned.headers(), None, &mut sink)
        .unwrap();
    assert!(output.is_none());
    assert_eq!(sink.events.first(), Some(&Event::Status(200)));
    assert!(
        sink.events
            .contains(&Event::Set(Name::ContentLength, "2048".into()))
    );
    assert!(sink.events.contains(&Event::Set(
        Name::CacheControl,
        "public, max-age=31536000, immutable".into()
    )));
    assert_eq!(sink.events.last(), Some(&Event::File(7, 0, 2048)));
}

/// keep a successful range response attached to its exact selected file span.
#[test]
fn selected_range_transfers_only_requested_window() {
    let mut sink = Sink::default();
    asset("GET", Some("bytes=10-19"), Freshness::default())
        .write(CachePolicy::RouteOwned.headers(), None, &mut sink)
        .unwrap();
    assert_eq!(sink.events.first(), Some(&Event::Status(206)));
    assert!(
        sink.events
            .contains(&Event::Set(Name::ContentRange, "bytes 10-19/2048".into()))
    );
    assert_eq!(sink.events.last(), Some(&Event::File(7, 10, 10)));
}

/// HEAD retains the representation length without transferring a file source.
#[test]
fn head_retains_length_without_file_transfer() {
    let mut sink = Sink::default();
    asset("HEAD", None, Freshness::default())
        .write(CachePolicy::RouteOwned.headers(), None, &mut sink)
        .unwrap();
    assert!(
        sink.events
            .contains(&Event::Set(Name::ContentLength, "2048".into()))
    );
    assert_eq!(sink.events.last(), Some(&Event::End(None)));
}

/// the static sender removes its own entity metadata on an exact freshness hit.
#[test]
fn not_modified_retains_validators_and_strips_static_entity_fields() {
    let AssetLookup::File {
        delivery: StaticFileDelivery::Send { headers, .. },
        ..
    } = asset("GET", None, Freshness::default())
    else {
        panic!("expected ordinary file");
    };
    let mut sink = Sink::default();
    asset(
        "GET",
        None,
        Freshness {
            if_none_match: Some(headers.etag.as_str()),
            ..Default::default()
        },
    )
    .write(CachePolicy::RouteOwned.headers(), None, &mut sink)
    .unwrap();
    assert_eq!(sink.events.first(), Some(&Event::Status(304)));
    assert!(sink.events.contains(&Event::Set(Name::Etag, headers.etag)));
    assert!(sink.events.contains(&Event::Remove(Name::ContentEncoding)));
    assert!(sink.events.contains(&Event::Remove(Name::ContentLanguage)));
    assert!(sink.events.contains(&Event::Remove(Name::ContentRange)));
    assert!(sink.events.contains(&Event::Remove(Name::ContentLength)));
    assert!(sink.events.contains(&Event::Remove(Name::ContentType)));
    assert_eq!(sink.events.last(), Some(&Event::End(None)));
}
