use super::*;
use html_fixed_selectors::storage::{Attribute, ElementFlags, ElementLimits, Item, QualifiedName};

const NOW_MS: i64 = 1_735_689_600_000;
const LIMITS: Limits = Limits {
    text_bytes: 256,
    legend_entries: 4,
    rows: 8,
};

struct Pacific;

impl OffsetSource for Pacific {
    // keep an explicit 2024 transition pair for the synthetic unit dates
    fn offset_seconds(&self, name: &str, ms: i64) -> Option<i32> {
        assert_eq!(name, "America/Los_Angeles");
        Some(if (1_710_064_800_000..1_730_624_400_000).contains(&ms) {
            -25_200
        } else {
            -28_800
        })
    }
}

struct FixtureHref(Option<&'static str>);

impl ResolvedHref for FixtureHref {
    // supply a typed property independently of the matched raw attribute
    fn resolved<'a>(&'a self, _: NodeId, _: &'a str) -> Option<Cow<'a, str>> {
        self.0.map(Cow::Borrowed)
    }
}

// append a named fixture element with the exact attribute spelling
fn element(tree: &mut Tree, parent: NodeId, tag: &str, attrs: &[(&str, &str)]) -> NodeId {
    let attributes: Vec<_> = attrs
        .iter()
        .map(|(name, value)| Attribute {
            name: QualifiedName {
                prefix: None,
                namespace: "",
                local: name,
            },
            value,
        })
        .collect();
    let id = tree
        .create_named_element(
            QualifiedName {
                prefix: None,
                namespace: "http://www.w3.org/1999/xhtml",
                local: tag,
            },
            &attributes,
            ElementFlags::default(),
        )
        .unwrap();
    tree.append(parent, Item::Node(id)).unwrap();
    id
}

// append an ordinary fixture text node
fn text(tree: &mut Tree, parent: NodeId, value: &str) {
    tree.append(parent, Item::Text(value)).unwrap();
}

// retain one matching legend record alongside an ordinary position cell
fn legend(tree: &mut Tree, position: &str, name: &str) {
    let root = tree.document();
    let row = element(tree, root, "tr", &[]);
    let cell = element(tree, row, "td", &[]);
    text(tree, cell, position);
    let cell = element(tree, row, "td", &[]);
    let anchor = element(
        tree,
        cell,
        "a",
        &[("id", "ctl_hylVessel"), ("href", "?vessel_id=999")],
    );
    text(tree, anchor, name);
}

// create one month and a cancellation row with two direction cells
fn row(tree: &mut Tree, day: &str) -> (NodeId, NodeId) {
    let root = tree.document();
    let month = element(tree, root, "div", &[("class", "leftnavbox")]);
    let title = element(tree, month, "h4", &[]);
    text(tree, title, "Cancellations 2024");
    let row = element(tree, month, "tr", &[("class", "addcancelcontent")]);
    let date = element(tree, row, "td", &[]);
    text(tree, date, day);
    let left = element(tree, row, "td", &[]);
    let right = element(tree, row, "td", &[]);
    (left, right)
}

// place a clock and optional vessel position within the exact child scope
fn entry(tree: &mut Tree, cell: NodeId, time: &str, position: Option<&str>) {
    let span = element(tree, cell, "span", &[]);
    let entry = element(tree, span, "div", &[]);
    let marker = element(tree, entry, "div", &[("class", "am")]);
    text(tree, marker, time);
    // omit the element itself when no position was supplied
    if let Some(value) = position {
        let marker = element(tree, entry, "span", &[]);
        text(tree, marker, value);
    }
}

// use a bounded tree independent of any parser or provider
fn fixture() -> Tree {
    Tree::with_element_limits(
        512,
        16 * 1024,
        ElementLimits {
            attributes_per_element: 3,
            attributes_total: 512,
            bytes: 16 * 1024,
        },
    )
    .unwrap()
}

// preserve both direction and stable timestamp ties while selecting the last legend value
#[test]
fn extracts_ordered_records_from_verified_tree_and_href() {
    let mut tree = fixture();
    legend(&mut tree, "3", "old");
    legend(&mut tree, "\u{a0}3", "new  & name");
    let (left, right) = row(&mut tree, "Sun 11/03");
    entry(&mut tree, left, "1:30", Some("3"));
    entry(&mut tree, right, "1:30", None);
    let bad = row(&mut tree, "2/30").0;
    entry(&mut tree, bad, "1:30", Some("1"));

    let values = extract(
        &tree,
        &Pacific,
        NOW_MS,
        &FixtureHref(Some("https://unit.invalid/?vessel_id=009")),
        LIMITS,
    )
    .unwrap();
    assert_eq!(values.len(), 2);
    let [left, right] = &values[..] else {
        unreachable!()
    };
    assert_eq!(left.epoch_seconds, 1_730_622_600);
    assert_eq!(right.epoch_seconds, left.epoch_seconds);
    assert_eq!((left.departure_id, left.arrival_id), ("17", "11"));
    assert_eq!((right.departure_id, right.arrival_id), ("11", "17"));
    assert_eq!(left.vessel_id.as_deref(), Some("009"));
    assert_eq!(left.vessel_name.as_deref(), Some("new & name"));
    assert_eq!(left.vessel_position, Some(3.0));
    assert_eq!(
        (
            right.vessel_id.as_ref(),
            right.vessel_name.as_ref(),
            right.vessel_position
        ),
        (None, None, None)
    );
}

// apply the pinned daylight gap and out-of-range Luxon clock assignment
#[test]
fn maps_gap_and_rollover_from_local_midnight() {
    let mut tree = fixture();
    let (left, _) = row(&mut tree, "3/10");
    entry(&mut tree, left, "2:30", None);
    let (left, _) = row(&mut tree, "11/3");
    entry(&mut tree, left, "25:99", None);
    let values = extract(&tree, &Pacific, NOW_MS, &FixtureHref(None), LIMITS).unwrap();
    assert_eq!(values[0].epoch_seconds, 1_710_066_600);
    assert_eq!(values[1].epoch_seconds, 1_730_716_740);
}

// retain the explicit small-year correction rather than treating it as general rollover
#[test]
fn restores_month_and_day_for_legacy_year_clock() {
    let early = Date::new(24, 12, 31).unwrap();
    let regular = Date::new(2024, 12, 31).unwrap();
    assert_eq!(roll_clock(early, 25, 30), Ok((early, 5_400_000)));
    assert_eq!(
        roll_clock(regular, 25, 30),
        Ok((Date::new(2025, 1, 1).unwrap(), 5_400_000))
    );
}

// preserve only the observable legacy object projections using plain rust values
#[test]
fn projects_intrinsics_and_explicit_proto_vessel() {
    let mut tree = fixture();
    legend(&mut tree, "__proto__", "vessel");
    let (left, _) = row(&mut tree, "11/3");
    entry(&mut tree, left, "8:00", Some("constructor"));
    entry(&mut tree, left, "8:02", Some("__proto__"));
    entry(&mut tree, left, "8:04", Some("name"));
    entry(&mut tree, left, "8:06", Some("-0"));
    let values = extract(
        &tree,
        &Pacific,
        NOW_MS,
        &FixtureHref(Some("?vessel_id=7")),
        LIMITS,
    )
    .unwrap();
    assert_eq!(values[0].vessel_name.as_deref(), Some("Object"));
    assert!(values[0].vessel_position.unwrap().is_nan());
    assert_eq!(values[1].vessel_name.as_deref(), Some("vessel"));
    assert_eq!(values[1].vessel_id.as_deref(), Some("7"));
    assert_eq!(values[2].vessel_name, None);
    assert_eq!(
        values[3].vessel_position.unwrap().to_bits(),
        (-0.0f64).to_bits()
    );
}

// reject local boundaries instead of returning a partial provider result
#[test]
fn fails_closed_on_missing_inputs_and_result_limits() {
    let mut tree = fixture();
    legend(&mut tree, "3", "vessel");
    assert_eq!(
        extract(&tree, &Pacific, NOW_MS, &FixtureHref(None), LIMITS).unwrap_err(),
        Error::MissingResolvedHref
    );
    let href = FixtureHref(Some("?vessel_id=7"));
    let limits = Limits {
        legend_entries: 0,
        ..LIMITS
    };
    assert_eq!(
        extract(&tree, &Pacific, NOW_MS, &href, limits).unwrap_err(),
        Error::LegendLimit
    );
    let (left, _) = row(&mut tree, "11/3");
    entry(&mut tree, left, "8:00", Some("3"));
    entry(&mut tree, left, "9:00", Some("3"));
    let limits = Limits { rows: 1, ..LIMITS };
    assert_eq!(
        extract(&tree, &Pacific, NOW_MS, &href, limits).unwrap_err(),
        Error::RowLimit
    );
}
