use super::*;
use html_fixed_selectors::storage::{Item, NodeId, TreeError};
use std::borrow::Cow;

const LIMITS: Limits = Limits {
    bytes: DecodeLimits {
        received_bytes: 8,
        text_bytes: 8,
    },
    rows: tide::Limits {
        text_bytes: 32,
        legend_entries: 2,
        rows: 4,
    },
    max_pending: 2,
};

struct NoOffsets;

impl OffsetSource for NoOffsets {
    // reject any timezone use on a receiver hold or skipped cache path
    fn offset_seconds(&self, _: &str, _: i64) -> Option<i32> {
        panic!("unexpected offset call");
    }
}

struct NoLinks;

impl ResolvedHref for NoLinks {
    // no unit fixture needs a resolved anchor property
    fn resolved<'a>(&'a self, _: NodeId, _: &'a str) -> Option<Cow<'a, str>> {
        panic!("unexpected href");
    }
}

// obtain a transport identity without constructing one from a raw value
fn start(flow: &mut Flow) -> FetchId {
    let Some(Request::Start(id)) = flow.begin(0, "17", "11").unwrap() else {
        panic!("expected a new attempt");
    };
    id
}

// never consult a parser on a failed raw body or a local decode ceiling
fn no_parse(_: &str) -> Result<(Tree, NoLinks), ()> {
    panic!("unexpected parser");
}

// local withdrawal cannot close a more recent join point
#[test]
fn local_body_hold_withdraws_only_the_exact_attempt() {
    let mut flow = Flow::new(LIMITS);
    let old = start(&mut flow);
    flow.reset();
    let new = start(&mut flow);
    assert_eq!(flow.headers(old, Ok(200)), Ok(Step::ReadBody));
    assert_eq!(
        flow.receive(old, Ok(&[0; 9]), &NoOffsets, 0, no_parse),
        Ok(BodyState::Held(LocalFailure::Decode(
            DecodeError::ReceivedLimit
        )))
    );
    assert!(matches!(flow.retire(old), Err(cache::Error::UnknownFetch)));
    assert!(matches!(flow.begin(1, "11", "17"), Ok(Some(Request::Join(id))) if id == new));
}

// distinguish canonical parse/body failures from a typed projection hold
#[test]
fn separates_provider_failures_from_an_invalid_local_projection() {
    let mut flow = Flow::new(LIMITS);
    let id = start(&mut flow);
    flow.headers(id, Ok(200)).unwrap();
    assert_eq!(
        flow.receive(id, Err(()), &NoOffsets, 0, no_parse),
        Ok(BodyState::Ready)
    );
    assert!(matches!(flow.retire(id), Ok(Err(Failure::Body))));

    let id = start(&mut flow);
    flow.headers(id, Ok(200)).unwrap();
    assert_eq!(
        flow.receive(
            id,
            Ok(b"body"),
            &NoOffsets,
            0,
            |_| Err::<(Tree, NoLinks), ()>(())
        ),
        Ok(BodyState::Ready)
    );
    assert!(matches!(flow.retire(id), Ok(Err(Failure::Parse))));

    let id = start(&mut flow);
    flow.headers(id, Ok(200)).unwrap();
    assert_eq!(
        flow.receive(id, Ok(b"body"), &NoOffsets, 0, |_| {
            let mut tree = Tree::new(4, 8).unwrap();
            let unnamed = tree.create_element().unwrap();
            tree.append(tree.document(), Item::Node(unnamed)).unwrap();
            Ok((tree, NoLinks))
        }),
        Ok(BodyState::Held(LocalFailure::Extraction(
            tide::Error::Tree(TreeError::MissingElementData)
        )))
    );
    assert!(matches!(flow.retire(id), Err(cache::Error::UnknownFetch)));
    let id = start(&mut flow);
    assert_eq!(flow.headers(id, Ok(200)), Ok(Step::ReadBody));
}

// preserve an inert refresh outcome for empty data and a separately reportable provider failure
#[test]
fn skips_planning_without_matching_data() {
    let input = || Schedule {
        date: "2025-01-15",
        departure_id: "17",
        arrival_id: "11",
        zone: Zone::FixedSeconds(0),
        vessels: &[],
        routes: &[],
        slots: &[0.0],
    };
    assert_eq!(
        plan_cached_refresh(Ok(&[]), input(), &NoOffsets, || panic!(), 0, |_| panic!()),
        Ok::<Refresh<()>, _>(Refresh::Unchanged)
    );
    assert_eq!(
        plan_cached_refresh(
            Err(Failure::Http(503)),
            input(),
            &NoOffsets,
            || panic!(),
            0,
            |_| panic!()
        ),
        Ok::<Refresh<()>, _>(Refresh::ProviderFailure(Failure::Http(503)))
    );
}

// unsupported routes never consume an outstanding request budget
#[test]
fn unsupported_route_precedes_cache_admission() {
    let mut flow = Flow::new(Limits {
        max_pending: 0,
        ..LIMITS
    });
    assert!(matches!(flow.begin(0, "11", "11"), Ok(None)));
    assert!(matches!(
        flow.begin(0, "11", "17"),
        Err(cache::Error::PendingLimit)
    ));
}
