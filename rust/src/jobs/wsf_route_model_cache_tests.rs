use std::collections::HashMap;

use super::*;
use crate::wsf_route_refresh::{WsfRouteDetails, WsfRouteProjection};

#[derive(Debug, Eq, PartialEq)]
struct StaticData {
    marker: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Terminal {
    id: String,
    name: String,
}

#[derive(Default)]
struct MateAuthority {
    lookups: Vec<String>,
    terminals: HashMap<String, Terminal>,
}

impl WsfRouteMateAuthority for MateAuthority {
    type Terminal = Terminal;

    /// Resolve one fixture terminal and record source lookup order.
    fn terminal_by_id(&mut self, terminal_id: &str) -> Option<Self::Terminal> {
        self.lookups.push(terminal_id.to_owned());
        self.terminals.get(terminal_id).cloned()
    }

    /// Stand in for the explicit installed locale comparator with deterministic fixture names.
    fn compare_terminal_names(
        &mut self,
        left: &Self::Terminal,
        right: &Self::Terminal,
    ) -> Ordering {
        left.name.cmp(&right.name)
    }
}

/// Construct one accepted provider/static route projection.
fn projection(route_id: &str, marker: &'static str) -> WsfRouteProjection<StaticData> {
    WsfRouteProjection {
        details: WsfRouteDetails {
            abbreviation: format!("R{route_id}"),
            crossing_time: 30.0,
            description: format!("route-{marker}"),
            route_id: route_id.to_owned(),
        },
        static_data: StaticData { marker },
    }
}

/// Construct and save one route through exact get-or-create behavior.
fn create(
    cache: &mut WsfRouteModelCache<StaticData>,
    route_id: &str,
    terminal_ids: &[&str],
) -> WsfRouteHandle<StaticData> {
    cache
        .get_or_create(
            projection(route_id, "initial"),
            terminal_ids
                .iter()
                .map(|value| (*value).to_owned())
                .collect(),
        )
        .route
}

/// Preserve initial save, ignored existing data, explicit save, and same-object identity.
#[test]
fn get_or_create_keeps_stable_identity_and_publication() {
    let mut cache = WsfRouteModelCache::new();
    let created = cache.get_or_create(
        projection("7", "first"),
        vec!["14".to_owned(), "5".to_owned()],
    );
    assert!(created.was_created);
    assert_eq!(cache.len(), 1);
    let first_publication = created.route.publication();

    let existing = cache.get_or_create(
        projection("7", "ignored"),
        vec!["1".to_owned(), "2".to_owned()],
    );
    assert!(!existing.was_created);
    assert!(existing.route.same_object(&created.route));
    assert!(Rc::ptr_eq(
        &first_publication,
        &existing.route.publication()
    ));
    assert_eq!(
        existing.route.publication().terminal_ids.as_ref(),
        ["14", "5"]
    );
    cache.save(&existing.route);
    assert!(
        cache
            .get("7")
            .expect("saved route")
            .same_object(&created.route)
    );
}

/// Merge pair endpoints existing-first and retain frozen reader publications.
#[test]
fn update_pair_appends_only_unseen_terminals_and_rejects_identity_change() {
    let mut cache = WsfRouteModelCache::new();
    let route = create(&mut cache, "7", &["1", "14"]);
    let before = route.publication();
    cache
        .update_pair(&route, projection("7", "updated"), "14", "5")
        .expect("pair update");
    cache.save(&route);

    let publication = route.publication();
    assert_eq!(publication.terminal_ids.as_ref(), ["1", "14", "5"]);
    assert_eq!(publication.projection.static_data.marker, "updated");
    assert_eq!(before.terminal_ids.as_ref(), ["1", "14"]);
    assert_eq!(before.projection.static_data.marker, "initial");
    let current = route.publication();
    assert_eq!(
        cache.update(&route, projection("8", "wrong"), vec!["1".to_owned()]),
        Err(WsfRouteIdentityMismatch {
            expected: "7".to_owned(),
            actual: "8".to_owned(),
        })
    );
    assert!(Rc::ptr_eq(&current, &route.publication()));
}

/// Match numeric Object.values order and routes-by-terminal filtering.
#[test]
fn route_order_and_terminal_query_follow_cacheable_model_enumeration() {
    let mut cache = WsfRouteModelCache::new();
    // insertion deliberately differs from integer-index enumeration order
    for (route_id, terminals) in [
        ("10", &["1"][..]),
        ("2", &["5"][..]),
        ("alpha", &["5"][..]),
        ("01", &["5"][..]),
        ("3", &["7"][..]),
    ] {
        create(&mut cache, route_id, terminals);
    }
    assert_eq!(
        cache
            .ordered_handles()
            .iter()
            .map(WsfRouteHandle::id)
            .collect::<Vec<_>>(),
        ["2", "3", "10", "alpha", "01"]
    );
    assert_eq!(
        cache
            .routes_by_terminal("5")
            .iter()
            .map(WsfRouteHandle::id)
            .collect::<Vec<_>>(),
        ["2", "alpha", "01"]
    );
}

/// Preserve reverse-prepend/dedup lookup order, missing skips, and final name sorting.
#[test]
fn route_mates_resolve_source_order_then_sort_by_explicit_name_authority() {
    let mut cache = WsfRouteModelCache::new();
    create(&mut cache, "2", &["1", "2", "3"]);
    create(&mut cache, "10", &["1", "3", "4"]);
    create(&mut cache, "alpha", &["1", "2", "5"]);
    let mut authority = MateAuthority {
        terminals: HashMap::from([
            (
                "2".to_owned(),
                Terminal {
                    id: "2".to_owned(),
                    name: "Zulu".to_owned(),
                },
            ),
            (
                "3".to_owned(),
                Terminal {
                    id: "3".to_owned(),
                    name: "Alpha".to_owned(),
                },
            ),
            (
                "5".to_owned(),
                Terminal {
                    id: "5".to_owned(),
                    name: "Middle".to_owned(),
                },
            ),
        ]),
        ..MateAuthority::default()
    };

    let mates = cache.route_mates("1", &mut authority);
    assert_eq!(authority.lookups, ["2", "5", "3", "4"]);
    assert_eq!(
        mates
            .iter()
            .map(|terminal| terminal.id.as_str())
            .collect::<Vec<_>>(),
        ["3", "5", "2"]
    );
}

/// Purge every route containing a removed terminal while detached readers remain valid.
#[test]
fn removed_route_purge_is_complete_and_reader_safe() {
    let mut cache = WsfRouteModelCache::new();
    let active = create(&mut cache, "7", &["5", "14"]);
    let removed = create(&mut cache, "8", &["19", "5"]);
    create(&mut cache, "9", &["5", "19"]);
    let removed_reader = removed.publication();

    assert_eq!(cache.purge_removed(), 2);
    assert_eq!(cache.len(), 1);
    assert!(cache.get("7").expect("active route").same_object(&active));
    assert!(cache.get("8").is_none());
    assert_eq!(removed_reader.terminal_ids.as_ref(), ["19", "5"]);
    cache.purge_all();
    assert!(cache.is_empty());
}
