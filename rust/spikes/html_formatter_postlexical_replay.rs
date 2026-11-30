//! Verify the composed postlexical stack and formatter tree against one pinned witness.

mod html_formatter_tree_witness;

use html_formatter_home_tree::Attribute;
use html_formatter_postlexical::{Limits, parse};
use html_formatter_tree_witness::{
    MAX_PER_CASE, MAX_WITNESS, TestResult, WitnessCase, attributes, run, string, verify_tree,
};
use html_text_stack::Token;

enum OwnedToken {
    Name(String),
    EndOpen {
        slash: bool,
        attributes: Vec<(String, String)>,
    },
    End(String),
    Text(String),
    Comment,
    Directive,
    Eof,
}

// admit only the exact two flag values in lexical records
fn flag(field: &str) -> TestResult<bool> {
    match field {
        "0" => Ok(false),
        "1" => Ok(true),
        _ => Err("invalid lexical flag".into()),
    }
}

// decode one normalized lexical event without interpreting html source
fn token(fields: &[&str]) -> TestResult<OwnedToken> {
    Ok(match fields {
        ["N", name] => OwnedToken::Name(string(name)?),
        ["S", slash, attrs @ ..] => OwnedToken::EndOpen {
            slash: flag(slash)?,
            attributes: attributes(attrs)?,
        },
        ["E", name] => OwnedToken::End(string(name)?),
        ["T", text] => OwnedToken::Text(string(text)?),
        ["B", "c"] => OwnedToken::Comment,
        ["B", "d"] => OwnedToken::Directive,
        ["Z"] => OwnedToken::Eof,
        _ => return Err("unrecognized lexical event".into()),
    })
}

// compose one lexical case and compare its exact retained tree and roots
fn compare(case: WitnessCase<'_, OwnedToken>) -> TestResult<(usize, usize)> {
    let views: Vec<_> = case
        .input
        .iter()
        .map(|token| {
            // borrow effective entries only for completed opening tags
            match token {
                OwnedToken::EndOpen { attributes, .. } => attributes
                    .iter()
                    .map(|(name, value)| Attribute { name, value })
                    .collect::<Vec<_>>(),
                _ => Vec::new(),
            }
        })
        .collect();
    let tokens: Vec<_> = case
        .input
        .iter()
        .zip(&views)
        .map(|(token, attributes)| match token {
            OwnedToken::Name(name) => Token::Name(name),
            OwnedToken::EndOpen { slash, .. } => Token::EndOpen {
                slash: *slash,
                attributes: attributes.as_slice(),
            },
            OwnedToken::End(name) => Token::End(name),
            OwnedToken::Text(text) => Token::Text(text),
            OwnedToken::Comment => Token::Comment,
            OwnedToken::Directive => Token::Directive,
            OwnedToken::Eof => Token::Eof,
        })
        .collect();
    let tree = parse(
        &tokens,
        Limits {
            stack: html_text_stack::Limits {
                tokens: MAX_PER_CASE,
                input_bytes: MAX_WITNESS,
                callbacks: MAX_PER_CASE,
                open_tags: MAX_PER_CASE,
                foreign_contexts: MAX_PER_CASE,
            },
            tree: html_formatter_home_tree::Limits {
                events: MAX_PER_CASE,
                nodes: MAX_PER_CASE,
                bytes: MAX_WITNESS,
                attributes: MAX_PER_CASE,
                depth: MAX_PER_CASE,
            },
        },
    )
    .map_err(|error| format!("{}: composed parse error {error:?}", case.label))?;
    verify_tree(case.label, &tree, case.rows, case.bases)
}

// read only capped stdin and report exact aggregate checks
fn main() -> TestResult<()> {
    run(token, compare)
}
