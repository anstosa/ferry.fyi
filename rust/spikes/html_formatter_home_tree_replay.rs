//! Verify ordered source-home trees against the installed handler's exact witness.

mod html_formatter_tree_witness;

use html_formatter_home_tree::{Attribute, Event, Limits, build};
use html_formatter_tree_witness::{
    MAX_PER_CASE, MAX_WITNESS, TestResult, WitnessCase, attributes, run, string, verify_tree,
};

enum OwnedEvent {
    Open(String, Vec<(String, String)>),
    Text(String),
    Other(Event<'static>),
}

// decode exact observed handler callbacks rather than interpreting html syntax
fn event(fields: &[&str]) -> TestResult<OwnedEvent> {
    Ok(match fields {
        ["O", name, attrs @ ..] => OwnedEvent::Open(string(name)?, attributes(attrs)?),
        ["T", data] => OwnedEvent::Text(string(data)?),
        ["C"] => OwnedEvent::Other(Event::Close),
        ["B", "c"] => OwnedEvent::Other(Event::Comment),
        ["B", "d"] => OwnedEvent::Other(Event::Directive),
        ["Z"] => OwnedEvent::Other(Event::Eof),
        _ => return Err("unrecognized handler event".into()),
    })
}

// compare one document and default roots without reporting any fixture contents
fn compare(case: WitnessCase<'_, OwnedEvent>) -> TestResult<(usize, usize)> {
    let views: Vec<_> = case
        .input
        .iter()
        .map(|event| {
            // borrow the retained ordered name and value pairs for each open
            match event {
                OwnedEvent::Open(_, attrs) => attrs
                    .iter()
                    .map(|(name, value)| Attribute { name, value })
                    .collect::<Vec<_>>(),
                _ => Vec::new(),
            }
        })
        .collect();
    let events: Vec<_> = case
        .input
        .iter()
        .zip(&views)
        .map(|(event, attributes)| match event {
            OwnedEvent::Open(name, _) => Event::Open { name, attributes },
            OwnedEvent::Text(data) => Event::Text(data),
            OwnedEvent::Other(event) => *event,
        })
        .collect();
    let tree = build(
        &events,
        Limits {
            events: MAX_PER_CASE,
            nodes: MAX_PER_CASE,
            bytes: MAX_WITNESS,
            attributes: MAX_PER_CASE,
            depth: MAX_PER_CASE,
        },
    )
    .map_err(|error| format!("{}: tree build error {error:?}", case.label))?;
    verify_tree(case.label, &tree, case.rows, case.bases)
}

// read only capped stdin and report exact aggregate checks
fn main() -> TestResult<()> {
    run(event, compare)
}
