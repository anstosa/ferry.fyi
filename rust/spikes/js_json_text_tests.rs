use super::*;

enum Item<'a> {
    Null,
    Bool(bool),
    Str(&'a str),
    Num(f64),
    Array(&'a [usize]),
    Object(&'a [(&'a str, usize)]),
}

struct Graph<'a>(&'a [Item<'a>]);

impl Json for Graph<'_> {
    type Node = usize;

    // classify one inert fixture node
    fn kind(&self, node: usize) -> Kind<'_> {
        match self.0[node] {
            Item::Null => Kind::Null,
            Item::Bool(value) => Kind::Bool(value),
            Item::Str(value) => Kind::String(value),
            Item::Num(value) => Kind::Number(value),
            Item::Array(_) => Kind::Array,
            Item::Object(_) => Kind::Object,
        }
    }

    // expose own keys rather than invoking an object property
    fn field(&self, node: usize, key: &str) -> Option<usize> {
        match self.0[node] {
            Item::Object(fields) => fields
                .iter()
                .find_map(|(name, node)| (*name == key).then_some(*node)),
            _ => None,
        }
    }

    // report a dense fixture's current count
    fn array_len(&self, node: usize) -> Option<usize> {
        match self.0[node] {
            Item::Array(children) => Some(children.len()),
            _ => None,
        }
    }

    // preserve the independent fixture order
    fn array_item(&self, node: usize, index: usize) -> Option<usize> {
        match self.0[node] {
            Item::Array(children) => children.get(index).copied(),
            _ => None,
        }
    }
}

const CAPS: Limits = Limits {
    bytes: 128,
    depth: 8,
    visits: 64,
};

#[test]
// keep null slots, empty nested arrays and every containing-array separator
fn nested_arrays_join_in_order() {
    let graph = Graph(&[
        Item::Array(&[1, 2, 3, 4, 5, 6]),
        Item::Null,
        Item::Array(&[7, 1, 8]),
        Item::Array(&[]),
        Item::Object(&[("valueOf", 1)]),
        Item::Num(-0.0),
        Item::Bool(false),
        Item::Str("Arrivée"),
        Item::Num(1e21),
    ]);
    assert_eq!(
        coerce(&graph, Some(0), CAPS).unwrap().as_str(),
        ",Arrivée,,1e+21,,[object Object],0,false"
    );
    assert_eq!(coerce(&graph, Some(1), CAPS).unwrap().as_str(), "null");
    assert_eq!(coerce(&graph, None, CAPS).unwrap().as_str(), "undefined");
}

#[test]
// only a noncallable own toString blocks the plain object primitive path
fn objects_are_not_json_serialized() {
    let graph = Graph(&[
        Item::Object(&[("__proto__", 1), ("valueOf", 1), ("Symbol.toStringTag", 1)]),
        Item::Str("inert"),
        Item::Object(&[("toString", 1)]),
        Item::Array(&[0, 2, 1]),
    ]);
    assert_eq!(
        coerce(&graph, Some(0), CAPS).unwrap().as_str(),
        "[object Object]"
    );
    assert!(matches!(
        coerce(&graph, Some(2), CAPS),
        Err(Error::Uncoercible)
    ));
    assert!(matches!(
        coerce(&graph, Some(3), CAPS),
        Err(Error::Uncoercible)
    ));
}

#[test]
// account for utf8 bytes rather than code points with both text paths
fn output_limit_applies_at_exact_byte_boundaries() {
    let graph = Graph(&[Item::Array(&[1, 1]), Item::Str("é")]);
    assert_eq!(
        coerce(&graph, Some(0), Limits { bytes: 5, ..CAPS })
            .unwrap()
            .as_str(),
        "é,é"
    );
    assert!(matches!(
        coerce(&graph, Some(0), Limits { bytes: 4, ..CAPS }),
        Err(Error::ByteLimit)
    ));
    assert!(matches!(
        coerce(&graph, Some(1), Limits { bytes: 1, ..CAPS }),
        Err(Error::ByteLimit)
    ));
}

#[test]
// cap both recursive-looking adapters and empty nested workloads
fn depth_and_visit_limits_are_independent() {
    let graph = Graph(&[Item::Array(&[1, 1]), Item::Array(&[]), Item::Array(&[2])]);
    assert_eq!(
        coerce(
            &graph,
            Some(0),
            Limits {
                depth: 2,
                visits: 3,
                ..CAPS
            }
        )
        .unwrap()
        .as_str(),
        ","
    );
    assert!(matches!(
        coerce(
            &graph,
            Some(0),
            Limits {
                depth: 2,
                visits: 2,
                ..CAPS
            }
        ),
        Err(Error::VisitLimit)
    ));
    assert!(matches!(
        coerce(&graph, Some(0), Limits { depth: 1, ..CAPS }),
        Err(Error::DepthLimit)
    ));
    assert!(matches!(
        coerce(&graph, Some(2), Limits { depth: 3, ..CAPS }),
        Err(Error::DepthLimit)
    ));
}
