use super::*;
use std::collections::BTreeSet;

// select one exact generated direction for focused validation cases
fn generated_entry(departing: &str, arriving: &str) -> WsfFarePolicyEntry<'static> {
    *FARE_COLLECTION_POLICY
        .iter()
        .find(|entry| {
            entry.departing_terminal_id == departing && entry.arriving_terminal_id == arriving
        })
        .expect("generated fixture direction exists")
}

// validate one fixture and return its exact error message
fn error_message(
    entries: &[WsfFarePolicyEntry<'_>],
    departing: &str,
    arriving: &str,
    generation: &str,
    now: i64,
) -> &'static str {
    validate_wsf_fare_collection_policy(entries, departing, arriving, generation, now)
        .unwrap_err()
        .as_str()
}

// retain all generated rows, directions and audit metadata from the actual source
#[test]
fn generated_policy_preserves_the_reviewed_table() {
    assert_eq!(FARE_COLLECTION_POLICY.len(), 38);
    assert_eq!(MAX_POLICY_REVIEW_AGE_DAYS, 90);
    assert_eq!(FARE_POLICY_REVIEWED_AT, "2026-07-19T16:00:00.000Z");
    assert_eq!(FARE_POLICY_REVIEWED_BY, "omx-fare-policy-audit");
    assert_eq!(
        FARE_POLICY_REVIEWED_CACHE_FLUSH_GENERATION,
        "/Date(1784494652500-0700)/"
    );
    let directions = FARE_COLLECTION_POLICY
        .iter()
        .map(|entry| (entry.departing_terminal_id, entry.arriving_terminal_id))
        .collect::<BTreeSet<_>>();
    assert_eq!(directions.len(), FARE_COLLECTION_POLICY.len());
    assert_eq!(
        FARE_COLLECTION_POLICY
            .iter()
            .filter(|entry| !entry.fare_collected)
            .count(),
        7
    );
    // every generated row retains the audited citation and provenance
    for entry in FARE_COLLECTION_POLICY {
        assert_eq!(entry.reviewed_at, FARE_POLICY_REVIEWED_AT);
        assert_eq!(entry.reviewed_by, FARE_POLICY_REVIEWED_BY);
        assert_eq!(
            entry.reviewed_for_cache_flush_generation,
            Some(FARE_POLICY_REVIEWED_CACHE_FLUSH_GENERATION)
        );
        assert!(!entry.source_url.contains("apiaccesscode"));
    }
    let collected = generated_entry("16", "21");
    let no_fare = generated_entry("21", "16");
    assert!(collected.fare_collected);
    assert!(!no_fare.fare_collected);
    assert_eq!(
        no_fare.no_fare_message,
        Some("No fares are collected at Tahlequah.")
    );
}

// accept exact freshness boundaries and any nonempty live generation
#[test]
fn validates_generation_and_review_age_boundaries() {
    let reviewed = parse_reviewed_at_millis(FARE_POLICY_REVIEWED_AT).unwrap();
    let boundary = reviewed + MAX_POLICY_REVIEW_AGE_DAYS * MILLIS_PER_DAY;
    assert!(
        validate_wsf_fare_collection_policy(
            &FARE_COLLECTION_POLICY,
            "16",
            "21",
            FARE_POLICY_REVIEWED_CACHE_FLUSH_GENERATION,
            boundary,
        )
        .is_ok()
    );
    assert!(
        validate_wsf_fare_collection_policy(
            &FARE_COLLECTION_POLICY,
            "16",
            "21",
            "generation-2",
            boundary,
        )
        .is_ok()
    );
    assert_eq!(
        error_message(
            &FARE_COLLECTION_POLICY,
            "16",
            "21",
            "generation-2",
            boundary + 1,
        ),
        "Fare policy is not recently audited."
    );
    assert_eq!(
        error_message(
            &FARE_COLLECTION_POLICY,
            "16",
            "21",
            "generation-2",
            reviewed - 1,
        ),
        "Fare policy is not recently audited."
    );
    assert_eq!(
        error_message(&FARE_COLLECTION_POLICY, "16", "21", "", reviewed,),
        "Fare policy is not recently audited."
    );
}

// distinguish missing and duplicate exact direction matches
#[test]
fn rejects_missing_and_duplicate_policy_rows() {
    let reviewed = parse_reviewed_at_millis(FARE_POLICY_REVIEWED_AT).unwrap();
    assert_eq!(
        error_message(
            &FARE_COLLECTION_POLICY,
            "999",
            "998",
            "generation",
            reviewed,
        ),
        "Missing fare policy."
    );
    let entry = generated_entry("16", "21");
    assert_eq!(
        error_message(&[entry, entry], "16", "21", "generation", reviewed,),
        "Duplicate fare policy."
    );
}

// reject invalid audit dates and incomplete no-fare explanations only
#[test]
fn validates_audit_date_and_no_fare_explanation() {
    let reviewed = parse_reviewed_at_millis(FARE_POLICY_REVIEWED_AT).unwrap();
    let collected = generated_entry("16", "21");
    let invalid_date = WsfFarePolicyEntry {
        reviewed_at: "not-a-date",
        ..collected
    };
    assert_eq!(
        error_message(&[invalid_date], "16", "21", "generation", reviewed,),
        "Fare policy is not recently audited."
    );

    let no_fare = generated_entry("21", "16");
    let missing_message = WsfFarePolicyEntry {
        no_fare_message: None,
        ..no_fare
    };
    assert_eq!(
        error_message(&[missing_message], "21", "16", "generation", reviewed,),
        "No-fare policy lacks an official explanation."
    );
    let empty_source = WsfFarePolicyEntry {
        no_fare_source_url: Some(""),
        ..no_fare
    };
    assert_eq!(
        error_message(&[empty_source], "21", "16", "generation", reviewed,),
        "No-fare policy lacks an official explanation."
    );
    let whitespace = WsfFarePolicyEntry {
        no_fare_message: Some(" "),
        no_fare_source_url: Some(" "),
        ..no_fare
    };
    assert!(
        validate_wsf_fare_collection_policy(&[whitespace], "21", "16", "generation", reviewed,)
            .is_ok()
    );
}

// parse the actual audited JavaScript ISO instant and fail closed outside that form
#[test]
fn parses_reviewed_iso_instants() {
    assert_eq!(
        parse_reviewed_at_millis(FARE_POLICY_REVIEWED_AT),
        Some(1_784_476_800_000)
    );
    assert_eq!(
        parse_reviewed_at_millis("2024-02-29T00:00:00.000Z"),
        Some(1_709_164_800_000)
    );
    assert_eq!(parse_reviewed_at_millis("2023-02-29T00:00:00.000Z"), None);
    assert_eq!(parse_reviewed_at_millis("2026-07-19T16:00:00Z"), None);
}

// emit stable actual-source differential observations for the isolated checker
#[test]
fn differential_protocol_matches_actual_source() {
    let reviewed = parse_reviewed_at_millis(FARE_POLICY_REVIEWED_AT).unwrap();
    let max_age = MAX_POLICY_REVIEW_AGE_DAYS * MILLIS_PER_DAY;
    println!("WSF fare policy oracle begin");
    println!(
        "table\tcount={}\tcollected={}\tnofare={}\tfirst={}:{}\tlast={}:{}",
        FARE_COLLECTION_POLICY.len(),
        FARE_COLLECTION_POLICY
            .iter()
            .filter(|entry| entry.fare_collected)
            .count(),
        FARE_COLLECTION_POLICY
            .iter()
            .filter(|entry| !entry.fare_collected)
            .count(),
        FARE_COLLECTION_POLICY[0].departing_terminal_id,
        FARE_COLLECTION_POLICY[0].arriving_terminal_id,
        FARE_COLLECTION_POLICY[37].departing_terminal_id,
        FARE_COLLECTION_POLICY[37].arriving_terminal_id,
    );

    let reviewed_generation = validate_wsf_fare_collection_policy(
        &FARE_COLLECTION_POLICY,
        "16",
        "21",
        FARE_POLICY_REVIEWED_CACHE_FLUSH_GENERATION,
        reviewed,
    );
    let changed_generation = validate_wsf_fare_collection_policy(
        &FARE_COLLECTION_POLICY,
        "16",
        "21",
        "generation-2",
        reviewed,
    );
    // render the actual validator's binary outcome without hiding its errors
    println!(
        "generation\treviewed={}\tchanged={}\tempty={}",
        if reviewed_generation.is_ok() {
            "ok"
        } else {
            "error"
        },
        if changed_generation.is_ok() {
            "ok"
        } else {
            "error"
        },
        error_message(&FARE_COLLECTION_POLICY, "16", "21", "", reviewed),
    );
    // retain the exact inclusive maximum-age decision in the protocol
    println!(
        "age\tboundary={}\told={}\tfuture={}",
        if validate_wsf_fare_collection_policy(
            &FARE_COLLECTION_POLICY,
            "16",
            "21",
            "generation",
            reviewed + max_age,
        )
        .is_ok()
        {
            "ok"
        } else {
            "error"
        },
        error_message(
            &FARE_COLLECTION_POLICY,
            "16",
            "21",
            "generation",
            reviewed + max_age + 1,
        ),
        error_message(
            &FARE_COLLECTION_POLICY,
            "16",
            "21",
            "generation",
            reviewed - 1,
        ),
    );

    let forward = validate_wsf_fare_collection_policy(
        &FARE_COLLECTION_POLICY,
        "16",
        "21",
        "generation",
        reviewed,
    )
    .unwrap();
    let reverse = validate_wsf_fare_collection_policy(
        &FARE_COLLECTION_POLICY,
        "21",
        "16",
        "generation",
        reviewed,
    )
    .unwrap();
    println!(
        "direction\tforward={}:{}:{}\treverse={}:{}:{}",
        forward.fare_collected,
        forward.policy_version,
        forward.round_trip,
        reverse.fare_collected,
        reverse.policy_version,
        reverse.round_trip,
    );

    let duplicate = generated_entry("16", "21");
    println!(
        "lookup\tmissing={}\tduplicate={}",
        error_message(
            &FARE_COLLECTION_POLICY,
            "999",
            "998",
            "generation",
            reviewed,
        ),
        error_message(&[duplicate, duplicate], "16", "21", "generation", reviewed,),
    );

    let no_fare = generated_entry("21", "16");
    let valid_no_fare =
        validate_wsf_fare_collection_policy(&[no_fare], "21", "16", "generation", reviewed)
            .unwrap();
    let malformed = WsfFarePolicyEntry {
        no_fare_message: None,
        ..no_fare
    };
    println!(
        "nofare\tmessage={}\tsource={}\tmalformed={}",
        valid_no_fare.no_fare_message.unwrap(),
        valid_no_fare.no_fare_source_url.unwrap(),
        error_message(&[malformed], "21", "16", "generation", reviewed,),
    );
    println!(
        "dates\taudited={}\tleap={}\tinvalid={}",
        reviewed,
        parse_reviewed_at_millis("2024-02-29T00:00:00.000Z").unwrap(),
        // the restricted audited parser fails closed on non-ISO fixture values
        if parse_reviewed_at_millis("not-a-date").is_none() {
            "invalid"
        } else {
            "valid"
        },
    );
    println!("WSF fare policy oracle end");
}
