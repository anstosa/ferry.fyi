//! Deterministic source vectors for the ticket lookup and saved-ticket policies.

use super::*;

struct FixtureParser;
impl TicketLookupUrlParser for FixtureParser {
    /// Use the actual Node URL projections for the closed fixture cases.
    fn parse_ticket_lookup_url(&self, raw: &str) -> Option<TicketLookupUrl> {
        let (pathname, search) = match raw {
            "https://example.invalid/path/a%2Fb?ticketId=low&VisualID=%20preferred%20" => {
                ("/path/a%2Fb", "?ticketId=low&VisualID=%20preferred%20")
            }
            "https://example.invalid/path/a%2Fb?VisualID=+&VisualID=ignored&id=next" => {
                ("/path/a%2Fb", "?VisualID=+&VisualID=ignored&id=next")
            }
            "https://example.invalid/path/a%2Fb/" => ("/path/a%2Fb/", ""),
            "https://example.invalid/path/%FF" => ("/path/%FF", ""),
            "https://example.invalid/" => ("/", ""),
            "https://example.invalid/?VisualID=%EF%BF%BD%FF" => ("/", "?VisualID=%EF%BF%BD%FF"),
            "https://example.invalid/?VisualID=%ZZ" => ("/", "?VisualID=%ZZ"),
            "https://example.invalid/path/a+b" => ("/path/a+b", ""),
            "mailto:fixture@example.invalid" => ("fixture@example.invalid", ""),
            _ => return None,
        };
        Some(TicketLookupUrl {
            pathname: pathname.into(),
            search: search.into(),
        })
    }
}

/// Compare closed source IDs, including first-value priority, strict and forgiving decoders.
#[test]
fn exact_source_lookup_id_cases() {
    for (name, raw, expected) in [
        ("plain", "  fixture  ", "fixture"),
        ("empty", "\u{feff}\u{00a0}", "\u{feff}\u{00a0}"),
        (
            "priority",
            "https://example.invalid/path/a%2Fb?ticketId=low&VisualID=%20preferred%20",
            "preferred",
        ),
        (
            "blank-duplicate",
            "https://example.invalid/path/a%2Fb?VisualID=+&VisualID=ignored&id=next",
            "next",
        ),
        ("path", "https://example.invalid/path/a%2Fb/", "a/b"),
        (
            "invalid-path",
            "https://example.invalid/path/%FF",
            "https://example.invalid/path/%FF",
        ),
        (
            "empty-path",
            "https://example.invalid/",
            "https://example.invalid/",
        ),
        ("form", "?id=other&VisualID=a+b%2Bc", "a b+c"),
        (
            "lossy",
            "https://example.invalid/?VisualID=%EF%BF%BD%FF",
            "\u{fffd}\u{fffd}",
        ),
        ("malformed", "https://example.invalid/?VisualID=%ZZ", "%ZZ"),
        ("path-plus", "https://example.invalid/path/a+b", "a+b"),
        (
            "non-special",
            "mailto:fixture@example.invalid",
            "fixture@example.invalid",
        ),
        ("case-sensitive", "visualid=lower&id=selected", "selected"),
    ] {
        let result = get_ticket_lookup_id(raw, &FixtureParser);
        assert_eq!(result, expected);
        // encode result bytes to avoid output delimiter ambiguity
        let bytes = result
            .as_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        println!("TICKET_ID\t{name}\t{bytes}");
    }
}

/// Saved QR wrappers decode once and retain malformed source-compatible text.
#[test]
fn exact_saved_lookup_id_cases() {
    for (name, raw, expected) in [
        ("saved-barcode", "  fixture ", "fixture"),
        ("saved-qr", "qr:%3FVisualID%3Dabc%252Bdef", "abc+def"),
        ("saved-malformed", "qr:%ZZ", "%ZZ"),
        ("saved-empty", "qr:", ""),
    ] {
        let result = get_saved_ticket_lookup_id(raw, &FixtureParser);
        assert_eq!(result, expected);
        let bytes = result
            .as_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        println!("TICKET_ID\t{name}\t{bytes}");
    }
}
