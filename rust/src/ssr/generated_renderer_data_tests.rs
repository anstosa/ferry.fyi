use super::*;

/// Unknown bytes must pass the actual snapshot validator before use.
#[test]
fn rejects_unvalidated_snapshot_bytes() {
    let untrusted = UnvalidatedJson::<PublicSsrSnapshot>::from_bytes(b"null".to_vec());
    assert!(untrusted.validate().is_err());
}

/// The exact generated wrapper retains the original validated snapshot allocation.
#[test]
fn validates_existing_snapshot_fixture() {
    let input = include_str!("about_snapshot_json_fixture.json");
    let (_, snapshot_and_template) = input.split_once("\"snapshot\":").unwrap();
    let (snapshot, _) = snapshot_and_template.rsplit_once(",\"template\":").unwrap();
    let validated = UnvalidatedJson::<PublicSsrSnapshot>::from_bytes(snapshot.as_bytes().to_vec())
        .validate()
        .unwrap();
    assert_eq!(validated.json(), snapshot.as_bytes());
}

/// Result data admits only the canonical literal mode.
#[test]
fn retains_exact_result_mode() {
    let result = PublicSsrRenderDocumentResult {
        html: "<main>fixture</main>".into(),
        mode: PublicSsrRenderMode::Snapshot,
    };
    assert_eq!(result.mode.as_str(), "snapshot");
}
