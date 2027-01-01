use super::*;
use crate::nws_geography::Routes;

const NOW: &str = "2027-01-01T00:00:30Z";
const SENT: &str = "2026-12-31T23:45:00Z";
const EXPIRES: &str = "2027-01-01T00:01:15Z";
const ENDS: &str = "2027-01-01T02:00:00Z";
const MARINE: &str = "PZZ134";

fn id(suffix: &str) -> String {
    format!("urn:oid:2.49.0.1.840.0.{suffix}")
}

// use the shape of actual nws cap features
fn message(key: &str, ugc: &[&str]) -> Value {
    let id = id(key);
    json!({
        "type": "Feature",
        "id": format!("https://api.weather.gov/alerts/{id}"),
        "geometry": null,
        "properties":{
            "id": id, "sent": SENT, "effective": SENT, "onset": ENDS,
            "expires": EXPIRES, "ends": ENDS, "messageType": "Alert",
            "status": "Actual", "scope": "Public", "urgency": "Expected",
            "event": "Gale Warning", "severity": "Moderate",
            "certainty": "Likely", "geocode": {"UGC": ugc}, "references": [],
            "headline": "Fixture warning", "description": "Fixture text"
        }
    })
}

// decode the repeated regional representation as a single observation
fn collection(features: Vec<Value>, previous: Option<&Snapshot>) -> Result<Snapshot, Unavailable> {
    collection_at(features, previous, NOW)
}

// control the provider observation and retirement clock together
fn collection_at(features: Vec<Value>, previous: Option<&Snapshot>, observed: &str)
    -> Result<Snapshot, Unavailable>
{
    let bytes = serde_json::to_vec(&json!({
        "type":"FeatureCollection", "updated": observed, "features": features
    }))
    .unwrap();
    Snapshot::decode(&bytes, previous, iso_millis(observed).unwrap())
}

// set one independently sourced event tracking line
fn track(message: &mut Value, action: &str, end: &str) {
    message["properties"]["parameters"]["VTEC"] =
        json!([format!("/O.{action}.KSEW.GL.W.0001.000000T0000Z-{end}/")]);
}

// link exactly to an older cap message
fn reference(source: &mut Value, target: &Value) {
    source["properties"]["references"] = json!([{
        "identifier":target["properties"]["id"],
        "sent":target["properties"]["sent"]
    }]);
}

#[test]
// cover expiry while the regional collection is still fresh
fn unresolved_expiry_is_not_a_current_empty_result() {
    let routes = Routes::load();
    let pair = routes.pair("11", "17").unwrap();
    let unaffected = routes.pair("7", "3").unwrap();
    let checked = iso_millis(NOW).unwrap();
    let cut = checked + 45_000;
    let message = message("ordinary", &[MARINE]);
    let snapshot = collection(vec![message.clone()], None).unwrap();
    let before = snapshot.project(&pair, checked, cut - 1).unwrap();
    assert_eq!(before.fresh_until, cut);
    assert_eq!(
        before.advisories[0]["displayUntil"],
        "2027-01-01T00:01:15.000Z"
    );
    assert!(matches!(
        snapshot.project(&pair, checked, cut),
        Err(Unavailable::Incomplete)
    ));
    assert!(matches!(
        snapshot.project(&pair, checked, cut + 1),
        Err(Unavailable::Incomplete)
    ));
    let repeated = collection(vec![message.clone()], Some(&snapshot)).unwrap();
    assert!(matches!(
        repeated.project(&pair, cut + 15_000, cut + 15_000),
        Err(Unavailable::Incomplete)
    ));
    assert!(
        snapshot
            .project(&unaffected, checked, cut)
            .unwrap()
            .advisories
            .is_empty()
    );
    let mut updated = message.clone();
    let updated_id = id("replacement");
    updated["id"] = json!(format!("https://api.weather.gov/alerts/{updated_id}"));
    updated["properties"]["id"] = json!(updated_id);
    updated["properties"]["messageType"] = json!("Update");
    updated["properties"]["sent"] = json!(EXPIRES);
    updated["properties"]["expires"] = json!("2027-01-01T03:00:00Z");
    reference(&mut updated, &message);
    let replacement = collection(vec![updated, message], Some(&snapshot)).unwrap();
    let rows = replacement
        .project(&pair, cut + 15_000, cut + 15_000)
        .unwrap();
    assert_eq!(rows.advisories.len(), 1);
    assert_eq!(rows.advisories[0]["id"], updated_id);
    assert!(
        collection(vec![], Some(&snapshot))
            .unwrap()
            .project(&pair, cut, cut)
            .unwrap()
            .advisories
            .is_empty()
    );
}

#[test]
// preserve early expiration and distinct tracking years
fn advance_expiration_keeps_the_event_until_its_proved_end() {
    let routes = Routes::load();
    let pair = routes.pair("17", "11").unwrap();
    let checked = iso_millis(NOW).unwrap();
    let mut original = message("december", &[MARINE]);
    track(&mut original, "NEW", "270101T0200Z");
    let mut expiry = message("advance-exp", &[MARINE]);
    expiry["properties"]["messageType"] = json!("Update");
    expiry["properties"]["sent"] = json!("2027-01-01T00:00:10Z");
    expiry["properties"]["expires"] = json!("2027-01-01T03:00:00Z");
    track(&mut expiry, "EXP", "270101T0001Z");
    reference(&mut expiry, &original);
    let mut new_year = message("january", &[MARINE]);
    new_year["properties"]["sent"] = json!("2027-01-01T00:00:01Z");
    new_year["properties"]["expires"] = json!("2027-01-01T03:00:00Z");
    track(&mut new_year, "NEW", "270101T0200Z");
    let snapshot = collection(
        vec![expiry.clone(), new_year.clone(), original.clone()],
        None,
    )
    .unwrap();
    let before = snapshot.project(&pair, checked, checked + 29_999).unwrap();
    assert_eq!(before.advisories.len(), 2);
    assert_eq!(before.fresh_until, checked + 30_000);
    let at = snapshot.project(&pair, checked, checked + 30_000).unwrap();
    assert_eq!(at.advisories.len(), 1);
    assert_eq!(at.advisories[0]["id"], id("january"));

    expiry["properties"]["expires"] = json!(EXPIRES);
    track(&mut expiry, "EXP", "270101T0200Z");
    let unresolved = collection(vec![expiry, original], None).unwrap();
    assert_eq!(
        unresolved
            .project(&pair, checked, checked + 44_999)
            .unwrap()
            .fresh_until,
        checked + 45_000
    );
    assert!(matches!(
        unresolved.project(&pair, checked, checked + 45_000),
        Err(Unavailable::Incomplete)
    ));
}

#[test]
// retire only the cancelled segments and preserve unrelated hazards
fn vtec_withdrawals_do_not_remove_other_geography_or_events() {
    let routes = Routes::load();
    let admiralty = routes.pair("17", "11").unwrap();
    let sound = routes.pair("3", "7").unwrap();
    let checked = iso_millis(NOW).unwrap();
    let mut original = message("old", &[MARINE, "PZZ135"]);
    track(&mut original, "NEW", "270101T0200Z");
    let mut cancelled = message("control", &[MARINE]);
    cancelled["properties"]["sent"] = json!(NOW);
    track(&mut cancelled, "CAN", "270101T0200Z");
    reference(&mut cancelled, &original);
    let mut standalone = message("other-event", &[MARINE]);
    standalone["properties"]["sent"] = json!("2027-01-01T00:00:01Z");
    track(&mut standalone, "NEW", "270101T0200Z");
    let initial = collection(vec![standalone.clone(), cancelled, original.clone()], None).unwrap();
    let absence = collection(vec![], Some(&initial)).unwrap();
    let returned = collection(vec![standalone, original], Some(&absence)).unwrap();
    // preserve surviving scope both before and after the control disappears
    for snapshot in [initial, returned] {
        let admiralty_rows = snapshot.project(&admiralty, checked, checked).unwrap().advisories;
        let sound_rows = snapshot.project(&sound, checked, checked).unwrap().advisories;
        assert_eq!(admiralty_rows.len(), 1);
        assert_eq!(admiralty_rows[0]["id"], id("other-event"));
        assert_eq!(sound_rows.len(), 1);
        assert_eq!(sound_rows[0]["id"], id("old"));
    }
}

#[test]
// keep exact cancelled issuances retired through regional turnover
fn cap_cancellation_survives_missing_control_and_publication() {
    let routes = Routes::load();
    let pair = routes.pair("11", "17").unwrap();
    let checked = iso_millis(NOW).unwrap();
    let original = message("cancelled", &[MARINE]);
    let initial = collection(vec![original.clone()], None).unwrap();
    let mut cancel = message("cap-cancel", &[MARINE]);
    cancel["properties"]["messageType"] = json!("Cancel");
    cancel["properties"]["sent"] = json!(NOW);
    reference(&mut cancel, &original);
    let together = collection(vec![original.clone(), cancel.clone()], None).unwrap();
    let lingering = collection(vec![original.clone()], Some(&together)).unwrap();
    assert!(lingering.project(&pair, checked, checked).unwrap().advisories.is_empty());
    let cancelled = collection(vec![cancel], Some(&initial)).unwrap();
    let absence = collection(vec![], Some(&cancelled)).unwrap();
    let independent = message("independent", &[MARINE]);
    let returned = collection(vec![original.clone(), independent], Some(&absence)).unwrap();
    let rows = returned.project(&pair, checked, checked).unwrap().advisories;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], id("independent"));

    let mut reissued = original;
    reissued["properties"]["sent"] = json!(NOW);
    let reissued = collection(vec![reissued], Some(&returned)).unwrap();
    let rows = reissued.project(&pair, checked, checked).unwrap().advisories;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], id("cancelled"));
    let pruned = collection_at(vec![], Some(&reissued), "2027-01-01T02:00:00.001Z").unwrap();
    assert!(pruned.retirements.by_message.is_empty());
}

#[test]
// remember an exact cancellation before the first observation of its target
fn cancellation_only_cold_start_retires_a_returning_publication() {
    let routes = Routes::load();
    let pair = routes.pair("11", "17").unwrap();
    let original = message("cold-target", &[MARINE]);
    let key = Message::decode(&original).unwrap().reference().unwrap();
    let mut cancel = message("cold-cancel", &[MARINE]);
    cancel["properties"]["messageType"] = json!("Cancel");
    cancel["properties"]["sent"] = json!(NOW);
    cancel["properties"]["expires"] = Value::Null;
    reference(&mut cancel, &original);
    let initial = collection(vec![cancel.clone()], None).unwrap();
    let repeated = collection_at(vec![cancel], Some(&initial), "2027-01-01T00:01:00Z").unwrap();
    assert_eq!(repeated.retirements.by_message[&key].len(), 1);
    assert_eq!(repeated.retirements.by_message[&key][0].through, None);

    let mut malformed = original.clone();
    malformed["properties"]["effective"] = Value::Null;
    let malformed = collection_at(vec![malformed], Some(&repeated), "2027-01-01T00:01:04Z").unwrap();
    assert_eq!(malformed.retirements.by_message[&key][0].through, None);
    let observed = "2027-01-01T00:01:10Z";
    let checked = iso_millis(observed).unwrap();
    let independent = message("cold-independent", &[MARINE]);
    let returned = collection_at(vec![original.clone(), independent], Some(&malformed), observed).unwrap();
    let rows = returned.project(&pair, checked, checked).unwrap().advisories;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], id("cold-independent"));
    assert_eq!(returned.retirements.by_message[&key][0].through, iso_millis(ENDS));

    let observed = "2027-01-05T00:00:00Z";
    let checked = iso_millis(observed).unwrap();
    let gap = collection_at(vec![], Some(&repeated), observed).unwrap();
    assert_eq!(gap.retirements.by_message[&key][0].through, None);
    let mut multi_day = original;
    multi_day["properties"]["expires"] = json!("2027-01-06T00:00:00Z");
    multi_day["properties"]["ends"] = json!("2027-01-07T00:00:00Z");
    let returned = collection_at(vec![multi_day], Some(&gap), observed).unwrap();
    assert!(returned.project(&pair, checked, checked).unwrap().advisories.is_empty());
    assert_eq!(returned.retirements.by_message[&key][0].through, iso_millis("2027-01-07T00:00:00Z"));
    let expired = collection_at(vec![], Some(&returned), "2027-01-07T00:00:00.001Z").unwrap();
    assert!(expired.retirements.by_message.is_empty());
}

#[test]
// retain a cancellation received after a gap in the target's membership
fn cancellation_after_a_target_gap_preserves_independent_issuance() {
    let routes = Routes::load();
    let pair = routes.pair("11", "17").unwrap();
    let checked = iso_millis(NOW).unwrap();
    let original = message("gap-target", &[MARINE]);
    let seen = collection(vec![original.clone()], None).unwrap();
    let gap = collection(vec![], Some(&seen)).unwrap();
    let mut cancel = message("gap-cancel", &[MARINE]);
    cancel["properties"]["messageType"] = json!("Cancel");
    cancel["properties"]["sent"] = json!(NOW);
    reference(&mut cancel, &original);
    let cancelled = collection(vec![cancel], Some(&gap)).unwrap();
    let missing = collection(vec![], Some(&cancelled)).unwrap();
    let returned = collection(
        vec![original.clone(), message("gap-independent", &[MARINE])],
        Some(&missing)
    ).unwrap();
    let rows = returned.project(&pair, checked, checked).unwrap().advisories;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], id("gap-independent"));

    let mut reissued = original;
    reissued["properties"]["sent"] = json!(NOW);
    let snapshot = collection(vec![reissued], Some(&returned)).unwrap();
    let rows = snapshot.project(&pair, checked, checked).unwrap().advisories;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], id("gap-target"));
}

#[test]
// preserve the existing proof when another retirement would exceed the bound
fn retirement_budget_fails_closed_without_eviction() {
    let prior = Message::decode(&message("known-retirement", &[MARINE])).unwrap();
    let another = Message::decode(&message("extra-retirement", &[MARINE])).unwrap();
    let now = iso_millis(NOW).unwrap();
    let mut held = Retirements::default();
    held.remember(&prior, None, None, now).unwrap();
    held.cost = RETIREMENT_BUDGET;
    held.remember(&prior, None, None, now).unwrap();
    assert_eq!(held.remember(&another, None, None, now), Err(Unavailable::RetirementContinuityLost));
    assert_eq!(held.remember_pending(another.reference().unwrap()), Err(Unavailable::RetirementContinuityLost));
    assert_eq!(held.by_message.len(), 1);
    assert_eq!(held.by_message.get(&prior.reference().unwrap()).unwrap().len(), 1);
}

#[test]
// retain the old warning when a geographically shifted update is malformed
fn invalid_update_cannot_retire_a_valid_warning() {
    let routes = Routes::load();
    let admiralty = routes.pair("11", "17").unwrap();
    let sound = routes.pair("3", "7").unwrap();
    let checked = iso_millis(NOW).unwrap();
    let original = message("prior-warning", &[MARINE]);
    let mut update = message("moved-warning", &["PZZ135"]);
    update["properties"]["messageType"] = json!("Update");
    update["properties"]["sent"] = json!(NOW);
    reference(&mut update, &original);
    // reject missing and contradictory timestamps before applying references
    for (field, value) in [("effective", Value::Null), ("expires", Value::Null), ("expires", json!(SENT))] {
        let mut invalid = update.clone();
        invalid["properties"][field] = value;
        let snapshot = collection(vec![invalid, original.clone()], None).unwrap();
        let rows = snapshot.project(&admiralty, checked, checked).unwrap().advisories;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["id"], id("prior-warning"));
        assert!(matches!(snapshot.project(&sound, checked, checked), Err(Unavailable::Incomplete)));
    }
    let mut malformed_area = update.clone();
    malformed_area["geometry"] = json!({"type":"Point","coordinates":[-122.3,47.6]});
    let malformed = collection(vec![malformed_area, original.clone()], None).unwrap();
    assert_eq!(malformed.project(&admiralty, checked, checked).unwrap().advisories.len(), 1);
    assert!(matches!(malformed.project(&sound, checked, checked), Err(Unavailable::Incomplete)));
    let valid = collection(vec![update, original], None).unwrap();
    assert!(valid.project(&admiralty, checked, checked).unwrap().advisories.is_empty());
    let rows = valid.project(&sound, checked, checked).unwrap().advisories;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], id("moved-warning"));
}

#[test]
// carry a proved expiration without removing its segment ahead of schedule
fn scheduled_expiration_survives_a_missing_control() {
    let routes = Routes::load();
    let pair = routes.pair("11", "17").unwrap();
    let checked = iso_millis(NOW).unwrap();
    let end = iso_millis("2027-01-01T00:01:00Z").unwrap();
    let mut old = message("proved-end", &[MARINE]);
    track(&mut old, "NEW", "270101T0200Z");
    let mut exp = message("end-control", &[MARINE]);
    exp["properties"]["messageType"] = json!("Update");
    exp["properties"]["sent"] = json!(NOW);
    track(&mut exp, "EXP", "270101T0001Z");
    reference(&mut exp, &old);
    let original = collection(vec![old.clone(), exp], None).unwrap();
    let returned = collection(vec![old], Some(&original)).unwrap();
    let before = returned.project(&pair, checked, end - 1).unwrap();
    assert_eq!(before.advisories.len(), 1);
    assert_eq!(before.fresh_until, end);
    assert!(returned.project(&pair, checked, end).unwrap().advisories.is_empty());
}

#[test]
// match a middle crossing and land anchor without broadening polygons
fn geometry_matches_the_selected_coverage_only() {
    let routes = Routes::load();
    let pair = routes.pair("11", "17").unwrap();
    let coast = routes.pair("3", "7").unwrap();
    let checked = iso_millis(NOW).unwrap();
    let mut crossing = message("mid", &[MARINE]);
    crossing["geometry"] = json!({"type":"Polygon","coordinates":[[
        [-122.742,48.119],[-122.739,48.119],[-122.739,48.1205],[-122.742,48.1205],[-122.742,48.119]
    ]]});
    let mut terminal = message("land", &["WAC035"]);
    terminal["properties"]["event"] = json!("Flood Warning");
    terminal["geometry"] = json!({"type":"Polygon","coordinates":[[
        [-122.511,47.6229],[-122.5106,47.6229],[-122.5106,47.6232],[-122.511,47.6232],[-122.511,47.6229]
    ]]});
    let mut off_route = crossing.clone();
    off_route["id"] = json!(format!(
        "https://api.weather.gov/alerts/{}",
        id("off-route")
    ));
    off_route["properties"]["id"] = json!(id("off-route"));
    off_route["geometry"] = json!({"type":"Polygon","coordinates":[[
        [-122.78,48.16],[-122.77,48.16],[-122.77,48.17],[-122.78,48.17],[-122.78,48.16]
    ]]});
    let region = collection(vec![terminal, crossing.clone(), off_route, crossing], None).unwrap();
    let found = region.project(&pair, checked, checked).unwrap().advisories;
    assert_eq!(found.len(), 1);
    assert_eq!(
        found[0]["relevance"],
        json!({"crossing":true,"terminalIds":[]})
    );
    let found = region.project(&coast, checked, checked).unwrap().advisories;
    assert_eq!(found.len(), 1);
    assert_eq!(
        found[0]["relevance"],
        json!({"crossing":false,"terminalIds":["3"]})
    );
}

#[test]
// scope collapsed rings as malformed geography only for affected pairs
fn collapsed_rings_cannot_prove_an_empty_crossing() {
    let routes = Routes::load();
    let pair = routes.pair("11", "17").unwrap();
    let unrelated = routes.pair("3", "7").unwrap();
    let checked = iso_millis(NOW).unwrap();
    let mut hazard = message("collapsed", &[MARINE]);
    hazard["geometry"] = json!({"type":"Polygon","coordinates":[[
        [-122.78,48.16],[-122.78,48.16],[-122.78,48.16],[-122.78,48.16]
    ]]});
    let snapshot = collection(vec![hazard], None).unwrap();
    assert!(matches!(snapshot.project(&pair, checked, checked), Err(Unavailable::Incomplete)));
    assert!(snapshot.project(&unrelated, checked, checked).unwrap().advisories.is_empty());
}

#[test]
// distinguish a known marine warning from an unclassified crossing hazard
fn precise_geography_needs_a_supported_product_classification() {
    let routes = Routes::load();
    let pair = routes.pair("11", "17").unwrap();
    let unrelated = routes.pair("3", "7").unwrap();
    let checked = iso_millis(NOW).unwrap();
    let mut hazard = message("water-polygon", &["bad-zone"]);
    hazard["properties"]["event"] = json!("Storm Warning");
    hazard["geometry"] = json!({"type":"Polygon","coordinates":[[
        [-122.742,48.119],[-122.739,48.119],[-122.739,48.1205],[-122.742,48.1205],[-122.742,48.119]
    ]]});
    let known = collection(vec![hazard.clone()], None).unwrap();
    assert_eq!(
        known
            .project(&pair, checked, checked)
            .unwrap()
            .advisories
            .len(),
        1
    );
    hazard["properties"]["event"] = json!("Unclassified Warning");
    hazard["properties"]["geocode"]["UGC"] = json!([]);
    let unknown = collection(vec![hazard], None).unwrap();
    assert!(matches!(
        unknown.project(&pair, checked, checked),
        Err(Unavailable::Incomplete)
    ));
    assert!(
        unknown
            .project(&unrelated, checked, checked)
            .unwrap()
            .advisories
            .is_empty()
    );
}

#[test]
// malformed local scope never establishes empty status
fn partial_and_nonoperational_messages_are_distinct() {
    let routes = Routes::load();
    let affected = routes.pair("11", "17").unwrap();
    let unaffected = routes.pair("3", "7").unwrap();
    let checked = iso_millis(NOW).unwrap();
    let mut malformed = message("malformed", &[MARINE]);
    malformed["geometry"] = json!({"type":"Point","coordinates":[-122.7,48.1]});
    let mut test = message("test", &[MARINE, "PZZ135"]);
    test["properties"]["status"] = json!("Exercise");
    let region = collection(vec![malformed, test], None).unwrap();
    assert!(matches!(
        region.project(&affected, checked, checked),
        Err(Unavailable::Incomplete)
    ));
    assert!(
        region
            .project(&unaffected, checked, checked)
            .unwrap()
            .advisories
            .is_empty()
    );
    assert!(matches!(Snapshot::decode(
        br#"{"type":"FeatureCollection","features":[],"pagination":{"next":"https://api.weather.gov/alerts?cursor=1"}}"#,
        None,
        checked
    ), Err(Unavailable::Incomplete)));
}

#[test]
// parse explicit timezone and reject out of calendar dates
fn source_clocks_preserve_utc_and_calendar_boundaries() {
    assert_eq!(iso_millis("2026-12-31T16:00:30-08:00"), iso_millis(NOW));
    assert_eq!(iso_millis("2027-02-29T00:00:00Z"), None);
    assert_eq!(iso_millis("2027-01-01T00:00:00"), None);
    assert_eq!(vtec_end("270101T0000Z"), iso_millis("2027-01-01T00:00:00Z"));
    assert_eq!(vtec_end("000000T0000Z"), None);
}
