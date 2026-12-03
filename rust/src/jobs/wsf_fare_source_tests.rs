use super::*;
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
enum Value {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<usize>),
    Object(BTreeMap<String, usize>),
}

#[derive(Default)]
struct Fixture {
    values: Vec<Value>,
}

impl Fixture {
    // store one decoded value and return its stable arena index
    fn push(&mut self, value: Value) -> usize {
        let index = self.values.len();
        self.values.push(value);
        index
    }

    // store one decoded null
    fn null(&mut self) -> usize {
        self.push(Value::Null)
    }

    // store one decoded boolean
    fn boolean(&mut self, value: bool) -> usize {
        self.push(Value::Bool(value))
    }

    // store one decoded number
    fn number(&mut self, value: f64) -> usize {
        self.push(Value::Number(value))
    }

    // store one decoded string
    fn string(&mut self, value: &str) -> usize {
        self.push(Value::String(value.to_owned()))
    }

    // store one dense decoded array
    fn array(&mut self, values: Vec<usize>) -> usize {
        self.push(Value::Array(values))
    }

    // store one decoded object with own fields
    fn object(&mut self, fields: Vec<(&str, usize)>) -> usize {
        let fields = fields
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect();
        self.push(Value::Object(fields))
    }

    // store one valid provider fare line item
    fn line_item(&mut self, id: f64, category: &str, label: &str) -> usize {
        let amount = self.number(12.5);
        let category = self.string(category);
        let direction_independent = self.boolean(true);
        let label = self.string(label);
        let id = self.number(id);
        self.object(vec![
            ("Amount", amount),
            ("Category", category),
            ("DirectionIndependent", direction_independent),
            ("FareLineItem", label),
            ("FareLineItemID", id),
        ])
    }

    // store one provider fare total with a caller-selected type node
    fn total(&mut self, amount_value: f64, total_type: usize) -> usize {
        let amount = self.number(amount_value);
        let brief = self.string(" Brief ");
        let description = self.string("Description");
        self.object(vec![
            ("Amount", amount),
            ("BriefDescription", brief),
            ("Description", description),
            ("TotalType", total_type),
        ])
    }
}

impl Json for Fixture {
    type Node = usize;

    // expose one arena value through the accepted decoded JSON view
    fn kind(&self, node: Self::Node) -> Kind<'_> {
        match &self.values[node] {
            Value::Null => Kind::Null,
            Value::Bool(value) => Kind::Bool(*value),
            Value::Number(value) => Kind::Number(*value),
            Value::String(value) => Kind::String(value),
            Value::Array(_) => Kind::Array,
            Value::Object(_) => Kind::Object,
        }
    }

    // read one own object field without coercion
    fn field(&self, node: Self::Node, name: &str) -> Option<Self::Node> {
        match &self.values[node] {
            Value::Object(fields) => fields.get(name).copied(),
            _ => None,
        }
    }

    // expose the length only for a decoded array
    fn array_len(&self, node: Self::Node) -> Option<usize> {
        match &self.values[node] {
            Value::Array(values) => Some(values.len()),
            _ => None,
        }
    }

    // read one present decoded array item
    fn array_item(&self, node: Self::Node, index: usize) -> Option<Self::Node> {
        match &self.values[node] {
            Value::Array(values) => values.get(index).copied(),
            _ => None,
        }
    }
}

// verify exact fixed URLs, generation guards and normalized selection joins
#[test]
fn builds_urls_and_normalizes_selections() {
    assert_eq!(
        fare_cache_flush_url(),
        "https://www.wsdot.wa.gov/ferries/api/fares/rest/cacheflushdate"
    );
    assert_eq!(
        fare_valid_date_range_url(),
        "https://www.wsdot.wa.gov/ferries/api/fares/rest/validdaterange"
    );
    assert_eq!(
        fare_terminals_url("2026-11-24"),
        "https://www.wsdot.wa.gov/ferries/api/fares/rest/terminals/2026-11-24"
    );
    assert_eq!(
        fare_terminal_mates_url("2026-11-24", "7"),
        "https://www.wsdot.wa.gov/ferries/api/fares/rest/terminalmates/2026-11-24/7"
    );
    assert_eq!(
        fare_terminal_combos_url("2026-11-24"),
        "https://www.wsdot.wa.gov/ferries/api/fares/rest/terminalcomboverbose/2026-11-24"
    );
    assert_eq!(
        fare_line_items_url("2026-11-24", "7", "3", true),
        "https://www.wsdot.wa.gov/ferries/api/fares/rest/farelineitems/2026-11-24/7/3/true"
    );

    let selections = vec![
        FareLineItemSelection {
            fare_line_item_id: 9.0,
            quantity: 1.0,
        },
        FareLineItemSelection {
            fare_line_item_id: 1.0,
            quantity: 2.0,
        },
        FareLineItemSelection {
            fare_line_item_id: 9.0,
            quantity: 3.0,
        },
        FareLineItemSelection {
            fare_line_item_id: 4.0,
            quantity: 0.0,
        },
    ];
    assert_eq!(
        normalize_fare_selections(&selections).unwrap(),
        vec![
            FareLineItemSelection {
                fare_line_item_id: 1.0,
                quantity: 2.0,
            },
            FareLineItemSelection {
                fare_line_item_id: 9.0,
                quantity: 4.0,
            },
        ]
    );
    assert_eq!(
        fare_totals_url("2026-11-24", "7", "3", true, &selections).unwrap(),
        "https://www.wsdot.wa.gov/ferries/api/fares/rest/faretotals/2026-11-24/7/3/true/1,9/2,4"
    );
    assert_eq!(
        fare_totals_url("2026-11-24", "7", "3", true, &[]),
        Err(WsfFareTotalsUrlError::InvalidRequest)
    );

    let invalid = [FareLineItemSelection {
        fare_line_item_id: 0.0,
        quantity: 1.0,
    }];
    assert_eq!(
        normalize_fare_selections(&invalid).unwrap_err().errors(),
        [INVALID_SELECTIONS]
    );

    let mut fixture = Fixture::default();
    let generation = fixture.string("  ");
    let empty = fixture.string("");
    let null = fixture.null();
    assert_eq!(
        project_fare_generation(&fixture, generation),
        Some("  ".to_owned())
    );
    assert_eq!(project_fare_generation(&fixture, empty), None);
    assert_eq!(project_fare_generation(&fixture, null), None);
}

// verify source ISO overflow days and exact .NET wrapper conversion
#[test]
fn projects_javascript_fare_dates() {
    assert!(is_fare_date("0000-01-01"));
    assert!(is_fare_date("2024-02-31"));
    assert!(is_fare_date("2024-04-31"));
    assert!(!is_fare_date("2024-00-01"));
    assert!(!is_fare_date("2024-13-01"));
    assert!(!is_fare_date("2024-01-00"));
    assert!(!is_fare_date("2024-01-32"));
    assert_eq!(
        fare_to_iso_date("2024-02-31"),
        Some("2024-02-31".to_owned())
    );
    assert_eq!(fare_to_iso_date("/Date(0)/"), Some("1970-01-01".to_owned()));
    assert_eq!(
        fare_to_iso_date("/Date(-86400000-0800)/"),
        Some("1969-12-31".to_owned())
    );
    assert_eq!(
        fare_to_iso_date("/Date(8640000000000000)/"),
        Some("+275760-09".to_owned())
    );
    assert_eq!(
        fare_to_iso_date("/Date(-8640000000000000)/"),
        Some("-271821-04".to_owned())
    );
    assert_eq!(fare_to_iso_date("/Date(8640000000000001)/"), None);
    assert_eq!(fare_to_iso_date("/Date(+0)/"), None);
    assert_eq!(fare_to_iso_date("/Date(0+800)/"), None);
}

// verify date-range nullish fallback and inclusive lexical comparison
#[test]
fn projects_and_checks_date_ranges() {
    let mut fixture = Fixture::default();
    let null = fixture.null();
    let fallback_start = fixture.string("2026-01-01");
    let primary_end = fixture.string("/Date(1798675200000)/");
    let range = fixture.object(vec![
        ("StartDate", null),
        ("DateFrom", fallback_start),
        ("EndDate", primary_end),
    ]);
    let projected = project_fare_date_range(&fixture, range).unwrap();
    assert_eq!(
        projected,
        WsfFareDateRange {
            end: "2026-12-31".to_owned(),
            start: "2026-01-01".to_owned(),
        }
    );
    assert!(fare_date_is_in_range("2026-01-01", &projected));
    assert!(fare_date_is_in_range("2026-12-31", &projected));
    assert!(!fare_date_is_in_range("2027-01-01", &projected));

    let wrong_primary = fixture.boolean(false);
    let fallback_end = fixture.string("2026-12-31");
    let invalid = fixture.object(vec![
        ("StartDate", wrong_primary),
        ("DateFrom", fallback_start),
        ("EndDate", fallback_end),
    ]);
    assert_eq!(project_fare_date_range(&fixture, invalid), None);
}

// verify numeric and string terminal identifiers match only exact JavaScript text
#[test]
fn checks_terminal_mate_and_combination_membership() {
    let mut fixture = Fixture::default();
    let departing_id = fixture.number(7.0);
    let departing = fixture.object(vec![("TerminalID", departing_id)]);
    let arriving_id = fixture.string("03");
    let arriving = fixture.object(vec![("TerminalID", arriving_id)]);
    let primitive = fixture.boolean(true);
    let terminals = fixture.array(vec![primitive, departing, arriving]);
    assert!(fare_terminals_include_pair(&fixture, terminals, "7", "03"));
    assert!(!fare_terminals_include_pair(
        &fixture, terminals, "7.0", "03"
    ));

    let mate_id = fixture.number(3.0);
    let mate = fixture.object(vec![("ArrivingTerminalID", mate_id)]);
    let mates = fixture.array(vec![primitive, mate]);
    assert!(fare_mates_include_arrival(&fixture, mates, "3"));
    assert!(!fare_mates_include_arrival(&fixture, mates, "03"));

    let combo_departing = fixture.string("7");
    let combo_arriving = fixture.number(3.0);
    let combo = fixture.object(vec![
        ("DepartingTerminalID", combo_departing),
        ("ArrivingTerminalID", combo_arriving),
    ]);
    let combos = fixture.array(vec![combo]);
    assert!(fare_combos_include_pair(&fixture, combos, "7", "3"));
    assert!(!fare_combos_include_pair(&fixture, combos, "7", "03"));
}

// verify line-item mapping, ECMAScript trim and exact invalid-row diagnostics
#[test]
fn validates_and_maps_fare_line_items() {
    let mut fixture = Fixture::default();
    let valid = fixture.line_item(101.0, " Adult ", " Passenger ");
    let valid_array = fixture.array(vec![valid]);
    assert_eq!(
        project_fare_line_items(&fixture, valid_array).unwrap(),
        vec![FareLineItem {
            amount: 12.5,
            category: " Adult ".to_owned(),
            direction_independent: true,
            id: 101.0,
            label: " Passenger ".to_owned(),
        }]
    );

    let blank = fixture.line_item(102.0, "\u{FEFF}", "Passenger");
    let invalid_array = fixture.array(vec![valid, blank]);
    assert_eq!(
        project_fare_line_items(&fixture, invalid_array)
            .unwrap_err()
            .errors(),
        ["Fare line item at index 1 does not match WSDOT's documented shape."]
    );

    let blank_label = fixture.line_item(103.0, "Adult", "\u{00A0}");
    let invalid_label_array = fixture.array(vec![blank_label]);
    assert_eq!(
        project_fare_line_items(&fixture, invalid_label_array)
            .unwrap_err()
            .errors(),
        ["Fare line item at index 0 does not match WSDOT's documented shape."]
    );

    let null = fixture.null();
    assert_eq!(
        project_fare_line_items(&fixture, null)
            .unwrap_err()
            .errors(),
        ["Expected an array of WSDOT fare line items."]
    );
}

// verify total-type mappings, exact row diagnostics and exactly-one-total guard
#[test]
fn validates_and_maps_fare_totals() {
    let mut fixture = Fixture::default();
    let depart_type = fixture.number(1.0);
    let either_type = fixture.string("Either");
    let return_type = fixture.number(2.0);
    let total_type = fixture.string("Total");
    let depart = fixture.total(10.0, depart_type);
    let either = fixture.total(15.0, either_type);
    let returning = fixture.total(5.0, return_type);
    let total = fixture.total(20.0, total_type);
    let valid = fixture.array(vec![depart, either, returning, total]);
    assert_eq!(
        project_fare_totals(&fixture, valid).unwrap(),
        vec![
            FareTotal {
                amount: 10.0,
                brief_description: " Brief ".to_owned(),
                description: "Description".to_owned(),
                r#type: FareTotalType::Depart,
            },
            FareTotal {
                amount: 15.0,
                brief_description: " Brief ".to_owned(),
                description: "Description".to_owned(),
                r#type: FareTotalType::Either,
            },
            FareTotal {
                amount: 5.0,
                brief_description: " Brief ".to_owned(),
                description: "Description".to_owned(),
                r#type: FareTotalType::Return,
            },
            FareTotal {
                amount: 20.0,
                brief_description: " Brief ".to_owned(),
                description: "Description".to_owned(),
                r#type: FareTotalType::Total,
            },
        ]
    );

    let wrong_type = fixture.string("total");
    let wrong = fixture.total(4.0, wrong_type);
    let invalid = fixture.array(vec![depart, wrong]);
    assert_eq!(
        project_fare_totals(&fixture, invalid).unwrap_err().errors(),
        ["Fare total at index 1 does not match WSDOT's documented shape."]
    );

    let duplicate = fixture.array(vec![total, total]);
    assert_eq!(
        project_fare_totals(&fixture, duplicate)
            .unwrap_err()
            .errors(),
        [INVALID_TOTAL_COUNT]
    );

    let null = fixture.null();
    assert_eq!(
        project_fare_totals(&fixture, null).unwrap_err().errors(),
        ["Expected an array of WSDOT fare totals."]
    );
}

// emit stable differential observations derived through every public projection
#[test]
fn differential_protocol_matches_actual_source() {
    let mut fixture = Fixture::default();
    let text = fixture.string("gen");
    let space = fixture.string("  ");
    let empty = fixture.string("");
    let null = fixture.null();
    let number = fixture.number(1.0);
    println!("WSF fare source oracle begin");
    println!(
        "generation\ttext={}\tspace={}\tempty={}\tnull={}\tnumber={}",
        project_fare_generation(&fixture, text).unwrap(),
        project_fare_generation(&fixture, space).unwrap(),
        project_fare_generation(&fixture, empty).unwrap_or_else(|| "undefined".to_owned()),
        project_fare_generation(&fixture, null).unwrap_or_else(|| "undefined".to_owned()),
        project_fare_generation(&fixture, number).unwrap_or_else(|| "undefined".to_owned())
    );
    println!(
        "date\tiso={}\tepoch={}\toffset={}\tmax={}\tmin={}\tover={}",
        fare_to_iso_date("2024-02-31").unwrap(),
        fare_to_iso_date("/Date(0)/").unwrap(),
        fare_to_iso_date("/Date(-86400000-0800)/").unwrap(),
        fare_to_iso_date("/Date(8640000000000000)/").unwrap(),
        fare_to_iso_date("/Date(-8640000000000000)/").unwrap(),
        fare_to_iso_date("/Date(8640000000000001)/").unwrap_or_else(|| "undefined".to_owned())
    );

    let range_start = fixture.string("2026-01-01");
    let range_end = fixture.string("/Date(1798675200000)/");
    let range_root = fixture.object(vec![("StartDate", range_start), ("EndDate", range_end)]);
    let range = project_fare_date_range(&fixture, range_root).unwrap();
    let wrong = fixture.boolean(false);
    let fallback = fixture.string("2026-01-01");
    let wrong_root = fixture.object(vec![
        ("StartDate", wrong),
        ("DateFrom", fallback),
        ("EndDate", range_end),
    ]);
    println!(
        "range\tstart={}\tend={}\tinside={}\toutside={}\twrong={}",
        range.start,
        range.end,
        fare_date_is_in_range("2026-02-31", &range),
        fare_date_is_in_range("2027-01-01", &range),
        project_fare_date_range(&fixture, wrong_root)
            .map_or_else(|| "undefined".to_owned(), |value| value.start)
    );

    let numeric_id = fixture.number(7.0);
    let string_id = fixture.string("07");
    println!(
        "ids\tnumber={}\tstring={}\tleading={}",
        exact_terminal_id(&fixture, numeric_id, "7"),
        exact_terminal_id(&fixture, string_id, "07"),
        exact_terminal_id(&fixture, numeric_id, "07")
    );

    let selections = [
        FareLineItemSelection {
            fare_line_item_id: 9.0,
            quantity: 1.0,
        },
        FareLineItemSelection {
            fare_line_item_id: 1.0,
            quantity: 2.0,
        },
        FareLineItemSelection {
            fare_line_item_id: 9.0,
            quantity: 3.0,
        },
    ];
    let normalized = normalize_fare_selections(&selections)
        .unwrap()
        .iter()
        .map(|selection| format!("{}:{}", selection.fare_line_item_id, selection.quantity))
        .collect::<Vec<_>>()
        .join(",");
    let invalid_selection = [FareLineItemSelection {
        fare_line_item_id: 1.5,
        quantity: 1.0,
    }];
    println!(
        "normalize\tvalid={}\tinvalid={}",
        normalized,
        normalize_fare_selections(&invalid_selection)
            .unwrap_err()
            .errors()
            .join("|")
    );

    let valid_item = fixture.line_item(101.0, " Adult ", " Passenger ");
    let blank_item = fixture.line_item(102.0, "Adult", "\u{FEFF}");
    let valid_items = fixture.array(vec![valid_item]);
    let invalid_items = fixture.array(vec![valid_item, blank_item]);
    let item = project_fare_line_items(&fixture, valid_items)
        .unwrap()
        .remove(0);
    println!(
        "lineitems\tvalid={}:{}:{}:{}:{}\tinvalid={}",
        item.id,
        item.amount,
        item.category,
        item.direction_independent,
        item.label,
        project_fare_line_items(&fixture, invalid_items)
            .unwrap_err()
            .errors()
            .join("|")
    );

    let depart_type = fixture.number(1.0);
    let either_type = fixture.string("Either");
    let return_type = fixture.number(2.0);
    let total_type = fixture.string("Total");
    let depart = fixture.total(10.0, depart_type);
    let either = fixture.total(15.0, either_type);
    let returning = fixture.total(5.0, return_type);
    let total = fixture.total(30.0, total_type);
    let valid_totals = fixture.array(vec![depart, either, returning, total]);
    let totals = project_fare_totals(&fixture, valid_totals)
        .unwrap()
        .iter()
        .map(|total| format!("{}:{}", total.r#type.as_str(), total.amount))
        .collect::<Vec<_>>()
        .join(",");
    let invalid_type = fixture.string("total");
    let invalid_total = fixture.total(1.0, invalid_type);
    let invalid_totals = fixture.array(vec![invalid_total]);
    let duplicate_totals = fixture.array(vec![total, total]);
    println!(
        "totals\tvalid={}\tinvalid={}\tduplicate={}",
        totals,
        project_fare_totals(&fixture, invalid_totals)
            .unwrap_err()
            .errors()
            .join("|"),
        project_fare_totals(&fixture, duplicate_totals)
            .unwrap_err()
            .errors()
            .join("|")
    );
    println!("WSF fare source oracle end");
}
