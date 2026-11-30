//! Compose the native raw HTML lexer with the verified source-order formatter stages.

use html_formatter_home_tree::Attribute as TreeAttribute;
use html_formatter_postlexical as postlexical;
use html_native_lexer::{self as lexer, Event as LexicalEvent, Lexed};
use html_nowrap_document as document;
use html_nowrap_layout::Mode;
use html_text_stack::Token;
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    pub lexer: lexer::Limits,
    pub postlexical: postlexical::Limits,
    pub document: document::Limits,
}

#[derive(Debug)]
pub enum Error {
    Lexer(lexer::Error),
    Postlexical(postlexical::Error),
    Document(document::Error),
    InvalidAttributeRange,
    Allocation,
}

impl From<lexer::Error> for Error {
    // retain raw-input admission and lexical failures
    fn from(error: lexer::Error) -> Self {
        Self::Lexer(error)
    }
}

impl From<postlexical::Error> for Error {
    // retain stack or source-order tree failures
    fn from(error: postlexical::Error) -> Self {
        Self::Postlexical(error)
    }
}

impl From<document::Error> for Error {
    // retain selector, marker, traversal, and layout failures
    fn from(error: document::Error) -> Self {
        Self::Document(error)
    }
}

// format one already admitted lexical result without interpreting raw source again
pub fn format_lexed(lexed: &Lexed<'_>, mode: Mode, limits: Limits) -> Result<String, Error> {
    let events = lexed.events();
    // admit the existing stream before allocating its adapted token views
    if events.len() > limits.postlexical.stack.tokens {
        return Err(postlexical::Error::Stack(html_text_stack::Error::TokenLimit).into());
    }
    let lexical_attributes = lexed.attributes();
    let mut attributes = Vec::new();
    attributes
        .try_reserve_exact(lexical_attributes.len())
        .map_err(|_| Error::Allocation)?;
    // retain the lexer's effective order and borrow all decoded strings
    for attribute in lexical_attributes {
        attributes.push(TreeAttribute {
            name: attribute.name.as_ref(),
            value: attribute.value.as_ref(),
        });
    }

    let mut tokens = Vec::new();
    tokens
        .try_reserve_exact(events.len())
        .map_err(|_| Error::Allocation)?;
    let mut attribute_cursor = 0;
    // translate only the already verified lexical vocabulary
    for event in events {
        let token = match event {
            LexicalEvent::Name(name) => Token::Name(name.as_ref()),
            LexicalEvent::End(name) => Token::End(name.as_ref()),
            LexicalEvent::EndOpen {
                slash,
                attributes: range,
            } => {
                // every effective attribute belongs to one completed open in source order
                if range.start != attribute_cursor || range.end < range.start {
                    return Err(Error::InvalidAttributeRange);
                }
                // reject a range that escapes the translated attribute arena
                let view = attributes
                    .get(range.clone())
                    .ok_or(Error::InvalidAttributeRange)?;
                attribute_cursor = range.end;
                Token::EndOpen {
                    slash: *slash,
                    attributes: view,
                }
            }
            LexicalEvent::Text(text) => Token::Text(text.as_ref()),
            LexicalEvent::Comment => Token::Comment,
            LexicalEvent::Directive => Token::Directive,
            LexicalEvent::Eof => Token::Eof,
        };
        tokens.push(token);
    }
    // hidden or abandoned attributes cannot escape the explicit open ranges
    if attribute_cursor != attributes.len() {
        return Err(Error::InvalidAttributeRange);
    }
    let tree = postlexical::parse(&tokens, limits.postlexical)?;
    Ok(document::format(&tree, mode, limits.document)?)
}

// match the converter's utf-16 prefix, projecting a split surrogate into utf-8
fn reference_prefix(raw: &str, units: usize) -> Result<Cow<'_, str>, Error> {
    // byte length bounds utf-16 length without an additional pass for common inputs
    if raw.len() <= units {
        return Ok(Cow::Borrowed(raw));
    }
    let mut remaining = units;
    // visit complete scalars until the configured prefix is reached
    for (offset, ch) in raw.char_indices() {
        // an exact scalar boundary keeps the original borrowed bytes
        if remaining == 0 {
            return Ok(Cow::Borrowed(&raw[..offset]));
        }
        match remaining.checked_sub(ch.len_utf16()) {
            Some(next) => remaining = next,
            None => {
                // javascript leaves one high surrogate here, encoded as replacement in utf-8
                let mut prefix = String::new();
                prefix
                    .try_reserve_exact(offset + '\u{fffd}'.len_utf8())
                    .map_err(|_| Error::Allocation)?;
                prefix.push_str(&raw[..offset]);
                prefix.push('\u{fffd}');
                return Ok(Cow::Owned(prefix));
            }
        }
    }
    Ok(Cow::Borrowed(raw))
}

// apply the reference utf-16 limit after the caller's stricter raw-byte admission
fn format_prefix(input: &str, mode: Mode, limits: Limits, units: usize) -> Result<String, Error> {
    // a small retained prefix does not allow bypassing the raw source cap
    if input.len() > limits.lexer.input_bytes {
        return Err(lexer::Error::InputLimit.into());
    }
    let prefix = reference_prefix(input, units)?;
    let lexed = lexer::tokenize(&prefix, limits.lexer)?;
    format_lexed(&lexed, mode, limits)
}

// lex and format one complete valid utf-8 document under explicit independent bounds
pub fn format(input: &str, mode: Mode, limits: Limits) -> Result<String, Error> {
    format_prefix(input, mode, limits, lexer::REFERENCE_UTF16_LIMIT)
}

#[cfg(test)]
#[path = "html_native_formatter_tests.rs"]
mod tests;
