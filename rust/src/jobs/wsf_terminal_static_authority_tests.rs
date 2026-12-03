use super::*;
use crate::wsf_terminal_refresh::{
    TerminalInfoRecord, TerminalWaitTimeRecord, WsfTerminalCoordinatePresence,
};

/// Build one provider record whose mutable fields reveal every override decision.
fn record(id: &str) -> Rc<TerminalCacheRecord<String, String>> {
    Rc::new(TerminalCacheRecord {
        abbreviation: "provider-abbreviation".to_owned(),
        bulletins: vec!["bulletin".to_owned()],
        cameras: vec!["camera".to_owned()],
        has_elevator: true,
        has_food: false,
        has_overhead_loading: true,
        has_restroom: false,
        has_waiting_room: true,
        id: id.to_owned(),
        info: TerminalInfoRecord {
            ada: WsfTerminalTextPresence::Value("ada".to_owned()),
            airport: "airport".to_owned(),
            bicycle: WsfTerminalTextPresence::Absent,
            construction: WsfTerminalTextPresence::Absent,
            food: WsfTerminalTextPresence::Absent,
            lost: WsfTerminalTextPresence::Absent,
            motorcycle: WsfTerminalTextPresence::Absent,
            parking: "parking".to_owned(),
            security: WsfTerminalTextPresence::Absent,
            train: WsfTerminalTextPresence::Absent,
            truck: WsfTerminalTextPresence::Absent,
        },
        latitude: WsfTerminalCoordinatePresence::Null,
        location_address: TerminalAddressRecord {
            city: WsfTerminalTextPresence::Value("Provider City".to_owned()),
            line_one: WsfTerminalTextPresence::Value("Provider Line".to_owned()),
            line_two: WsfTerminalTextPresence::Value("Provider Line Two".to_owned()),
            state: WsfTerminalTextPresence::Value("OR".to_owned()),
            zip: WsfTerminalTextPresence::Value("00000".to_owned()),
        },
        location_link: WsfTerminalTextPresence::Value("https://provider.test/location".to_owned()),
        location_order: WsfTerminalLocationOrder::Provider,
        longitude: WsfTerminalCoordinatePresence::Absent,
        name: "Provider Name".to_owned(),
        terminal_url: "https://provider.test/terminal".to_owned(),
        wait_times: vec![TerminalWaitTimeRecord {
            description: "wait".to_owned(),
            time: 12.0,
            title: WsfTerminalTextPresence::Absent,
        }],
    })
}

/// Apply one known static override without spelling its infallible error type repeatedly.
fn projection(
    authority: &mut WsfTerminalStaticAuthority,
    id: &str,
) -> WsfTerminalOverrideProjection<String, String> {
    authority
        .terminal_override(id, record(id))
        .expect("infallible held lookup")
        .expect("known terminal")
}

/// Every generated row resolves by exact ID and preserves all static catalog fields.
#[test]
fn all_generated_terminals_apply_exact_static_fields() {
    let mut authority = WsfTerminalStaticAuthority;
    assert_eq!(authority.len(), 19);
    assert!(!authority.is_empty());
    let mut location_count = 0;
    let mut alias_count = 0;
    // validate the generated table through the public trait boundary
    for terminal in GENERATED_TERMINAL_OVERRIDES {
        let projected = projection(&mut authority, terminal.id);
        assert_eq!(projected.record.id, terminal.id);
        assert_eq!(projected.record.abbreviation, terminal.abbreviation);
        assert_eq!(projected.record.name, terminal.name);
        assert_eq!(projected.static_data.popularity, terminal.popularity);
        assert_eq!(projected.static_data.slug, terminal.slug);
        assert_eq!(
            projected.static_data.vessel_watch_url,
            terminal.vessel_watch_url
        );
        assert_eq!(projected.static_data.aliases, terminal.aliases.to_vec());
        assert_eq!(
            authority.public_terminal_slug(terminal.id),
            Some(terminal.slug)
        );
        alias_count += terminal.aliases.len();
        // only configured rows replace the provider's complete location object
        if let Some(location) = terminal.location {
            location_count += 1;
            assert_eq!(
                projected.record.location_order,
                WsfTerminalLocationOrder::Static
            );
            assert!(configured_text_matches(
                &projected.record.location_address.line_two,
                location.line_two
            ));
            assert_eq!(
                projected.record.latitude,
                WsfTerminalCoordinatePresence::Value(location.latitude)
            );
            assert_eq!(
                projected.record.longitude,
                WsfTerminalCoordinatePresence::Value(location.longitude)
            );
            assert_eq!(
                projected.record.location_link.as_deref(),
                Some(location.link)
            );
            assert_eq!(
                projected.record.location_address.line_one.as_deref(),
                location.line_one
            );
            assert_eq!(
                projected.record.location_address.line_two.as_deref(),
                location.line_two
            );
            assert_eq!(
                projected.record.location_address.city.as_deref(),
                location.city
            );
            assert_eq!(
                projected.record.location_address.state.as_deref(),
                location.state
            );
            assert_eq!(
                projected.record.location_address.zip.as_deref(),
                location.zip
            );
        } else {
            assert_eq!(
                projected.record.location_order,
                WsfTerminalLocationOrder::Provider
            );
            assert_eq!(
                projected.record.latitude,
                WsfTerminalCoordinatePresence::Null
            );
            assert_eq!(
                projected.record.longitude,
                WsfTerminalCoordinatePresence::Absent
            );
            assert_eq!(
                projected.record.location_link.as_deref(),
                Some("https://provider.test/location")
            );
            assert_eq!(
                projected.record.location_address.line_two.as_deref(),
                Some("Provider Line Two")
            );
        }
    }
    assert_eq!(location_count, 5);
    assert_eq!(alias_count, 71);
}

/// A known save uses copy-on-write while preserving all provider-owned nonoverride fields.
#[test]
fn known_override_preserves_prior_snapshot_and_provider_fields() {
    let mut authority = WsfTerminalStaticAuthority;
    let original = record("5");
    let projected = authority
        .terminal_override("5", Rc::clone(&original))
        .unwrap()
        .unwrap();
    assert_eq!(original.name, "Provider Name");
    assert_eq!(original.abbreviation, "provider-abbreviation");
    assert_eq!(
        original.location_address.line_two.as_deref(),
        Some("Provider Line Two")
    );
    assert_eq!(projected.record.name, "Clinton");
    assert_eq!(projected.record.abbreviation, "CLI");
    assert_eq!(
        projected.record.location_address.line_two,
        WsfTerminalTextPresence::Null
    );
    assert_eq!(projected.record.bulletins, original.bulletins);
    assert_eq!(projected.record.cameras, original.cameras);
    assert_eq!(projected.record.info, original.info);
    assert_eq!(projected.record.terminal_url, original.terminal_url);
    assert_eq!(projected.record.wait_times, original.wait_times);
}

/// Repeated exact saves avoid cloning the record's provider-owned collections and strings.
#[test]
fn repeated_exact_override_retains_record_allocation() {
    let mut authority = WsfTerminalStaticAuthority;
    let first = projection(&mut authority, "5");
    let retained = Rc::clone(&first.record);
    let repeated = authority
        .terminal_override("5", first.record)
        .unwrap()
        .unwrap();
    assert!(Rc::ptr_eq(&retained, &repeated.record));

    let first_without_location = projection(&mut authority, "14");
    let retained_without_location = Rc::clone(&first_without_location.record);
    let repeated_without_location = authority
        .terminal_override("14", first_without_location.record)
        .unwrap()
        .unwrap();
    assert!(Rc::ptr_eq(
        &retained_without_location,
        &repeated_without_location.record
    ));
}

/// Unknown or string-mismatched IDs have no static authority and publish no substitute.
#[test]
fn unknown_terminal_and_numeric_like_id_do_not_coerce() {
    let mut authority = WsfTerminalStaticAuthority;
    assert!(
        authority
            .terminal_override("999", record("999"))
            .unwrap()
            .is_none()
    );
    assert!(
        authority
            .terminal_override("05", record("05"))
            .unwrap()
            .is_none()
    );
    assert_eq!(authority.public_terminal_slug("999"), None);
    assert_eq!(authority.public_terminal_slug("05"), None);
}

/// Emit one source-derived trace for comparison with the Node canonical-data oracle.
#[test]
fn generated_catalog_trace_matches_canonical_shape() {
    let ids = GENERATED_TERMINAL_OVERRIDES
        .iter()
        .map(|terminal| format!("\"{}\"", terminal.id))
        .collect::<Vec<_>>()
        .join(",");
    let slugs = GENERATED_TERMINAL_OVERRIDES
        .iter()
        .map(|terminal| format!("\"{}\"", terminal.slug))
        .collect::<Vec<_>>()
        .join(",");
    let locations = GENERATED_TERMINAL_OVERRIDES
        .iter()
        .filter(|terminal| terminal.location.is_some())
        .count();
    let aliases = GENERATED_TERMINAL_OVERRIDES
        .iter()
        .map(|terminal| terminal.aliases.len())
        .sum::<usize>();
    println!(
        "TRACE [\"terminal-static-authority\",{{\"ids\":[{ids}],\"locations\":{locations},\"aliases\":{aliases},\"slugs\":[{slugs}]}}]"
    );
}
