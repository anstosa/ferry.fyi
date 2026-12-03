//! Compare the bounded stack against the pinned tokenizer and handler trace pairs.

use html_text_stack::{Callback, Limits, Token, replay};
use std::io::{self, Read};

const MAX_WITNESS: usize = 128 * 1024;
const MAX_EVENTS: usize = 256;
type TestResult<T> = Result<T, Box<dyn std::error::Error>>;

enum OwnedToken {
    Name(String),
    End(String),
    Text(String),
    Other(Token<'static>),
}

impl OwnedToken {
    // borrow inert event payloads without cloning them into the stack
    fn borrowed(&self) -> Token<'_> {
        match self {
            Self::Name(value) => Token::Name(value),
            Self::End(value) => Token::End(value),
            Self::Text(value) => Token::Text(value),
            Self::Other(token) => *token,
        }
    }
}

struct Case<'a> {
    label: &'a str,
    input: Vec<OwnedToken>,
    expected: Option<Vec<&'a str>>,
}

// decode only canonical lowercase fixture hexadecimal
fn nibble(byte: u8) -> Result<u8, &'static str> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        _ => Err("invalid byte hexadecimal"),
    }
}

// preserve every byte including whitespace and control characters
fn decode(value: &str) -> TestResult<String> {
    // reject an incomplete final byte rather than truncating the fixture
    if !value.len().is_multiple_of(2) {
        return Err("incomplete byte hexadecimal".into());
    }
    let bytes = value
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| Ok((nibble(pair[0])? << 4) | nibble(pair[1])?))
        .collect::<Result<Vec<u8>, &'static str>>()?;
    Ok(String::from_utf8(bytes)?)
}

// validate the only two supported flag spellings
fn flag(value: &str) -> TestResult<bool> {
    match value {
        "0" => Ok(false),
        "1" => Ok(true),
        _ => Err("invalid event flag".into()),
    }
}

// keep the lexical event vocabulary separate from outgoing handler callbacks
fn parse_token(fields: &[&str]) -> TestResult<OwnedToken> {
    let token = match fields {
        ["N", name] => OwnedToken::Name(decode(name)?),
        ["S", slash] => OwnedToken::Other(Token::EndOpen {
            slash: flag(slash)?,
            attributes: (),
        }),
        ["E", name] => OwnedToken::End(decode(name)?),
        ["T", text] => OwnedToken::Text(decode(text)?),
        ["Z"] => OwnedToken::Other(Token::Eof),
        _ => return Err("invalid lexical event".into()),
    };
    Ok(token)
}

// compare only exactly matched callback variants and values
fn compare_callback(record: &str, callback: Callback<'_>) -> TestResult<bool> {
    let fields: Vec<_> = record.split('\t').collect();
    let matched = match (fields.as_slice(), callback) {
        (
            ["O", expected, expected_flag],
            Callback::Open {
                name,
                implied,
                attributes: (),
            },
        )
        | (["C", expected, expected_flag], Callback::Close { name, implied }) => {
            name == decode(expected)? && implied == flag(expected_flag)?
        }
        (["X", expected], Callback::Text(text)) => text == decode(expected)?,
        _ => false,
    };
    Ok(matched)
}

// compare one complete ordered trace without printing raw fixture data
fn compare(case: Case<'_>) -> TestResult<usize> {
    let tokens: Vec<_> = case.input.iter().map(OwnedToken::borrowed).collect();
    let result = replay(
        &tokens,
        Limits {
            tokens: MAX_EVENTS,
            input_bytes: MAX_WITNESS,
            callbacks: MAX_EVENTS,
            open_tags: MAX_EVENTS,
            foreign_contexts: MAX_EVENTS,
        },
    )
    .map_err(|error| format!("{}: stack error {error:?}", case.label))?;
    let expected = case.expected.ok_or("missing expected trace")?;
    // reject both truncated and extra callback rows
    if expected.len() != result.len() {
        return Err(format!("{}: callback count differs", case.label).into());
    }
    let count = result.len();
    // check exact order and content only after the count matches
    for (index, (expected, actual)) in expected.into_iter().zip(result).enumerate() {
        // report only bounded case labels and the position of a difference
        if !compare_callback(expected, actual)? {
            return Err(format!("{}: callback differs at {}", case.label, index + 1).into());
        }
    }
    Ok(count)
}

// require a complete corpus and distinguish its two event domains
fn witness(input: &str) -> TestResult<(usize, usize)> {
    let records = input.strip_suffix('\n').ok_or("missing final terminator")?;
    let mut current = None::<Case<'_>>;
    let mut count = 0;
    let mut callbacks = 0;
    // visit every record including malformed empty lines
    for record in records.split('\n') {
        let fields: Vec<_> = record.split('\t').collect();
        match fields.as_slice() {
            ["CASE", label] if current.is_none() => {
                // labels are inert diagnostics, not arbitrary text channels
                if label.is_empty()
                    || label.len() > 64
                    || !label.bytes().all(|byte| {
                        byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'
                    })
                {
                    return Err("invalid fixture label".into());
                }
                current = Some(Case {
                    label,
                    input: Vec::new(),
                    expected: None,
                });
            }
            ["EXPECT"] => {
                let case = current.as_mut().ok_or("expected trace outside case")?;
                // each case has exactly one boundary between lexical and handler events
                if case.expected.is_some() {
                    return Err("duplicate expected marker".into());
                }
                case.expected = Some(Vec::new());
            }
            ["END"] => {
                callbacks += compare(current.take().ok_or("end outside case")?)?;
                count += 1;
            }
            _ => {
                let case = current.as_mut().ok_or("event outside case")?;
                // use independent event budgets for the two sections
                if let Some(expected) = case.expected.as_mut() {
                    // reject unknown handler row tags before interpreting the lexical input
                    if expected.len() == MAX_EVENTS || !matches!(fields[0], "O" | "C" | "X") {
                        return Err("invalid handler trace record".into());
                    }
                    expected.push(record);
                } else {
                    // bound the complete lexical trace before parsing
                    if case.input.len() == MAX_EVENTS {
                        return Err("too many lexical events".into());
                    }
                    case.input.push(parse_token(&fields)?);
                }
            }
        }
    }
    // no partial or empty trace is a success
    if current.is_some() || count == 0 {
        return Err("incomplete stack witness".into());
    }
    Ok((count, callbacks))
}

// read only the checked stdin witness and emit the aggregate exact count
fn main() -> TestResult<()> {
    let mut input = Vec::new();
    io::stdin()
        .take((MAX_WITNESS + 1) as u64)
        .read_to_end(&mut input)?;
    // keep an overflow byte distinct from a complete bounded witness
    if input.len() > MAX_WITNESS {
        return Err("witness exceeds input limit".into());
    }
    let (cases, callbacks) = witness(std::str::from_utf8(&input)?)?;
    println!("matched {cases} stack cases and {callbacks} handler callbacks");
    Ok(())
}
