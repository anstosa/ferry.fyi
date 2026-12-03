//! Replay bounded normalized lexer events into the installed formatter's home tree.
//! Attribute slices are already decoded, deduplicated and in effective enumeration order.

use html_formatter_home_tree::{self as home, Attribute, Event, Tree};
use html_text_stack::{self as stack, Callback, Token};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    pub stack: stack::Limits,
    pub tree: home::Limits,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Stack(stack::Error),
    Tree(home::Error),
}

impl From<stack::Error> for Error {
    // retain the originating lexer-event or stack admission failure
    fn from(error: stack::Error) -> Self {
        Self::Stack(error)
    }
}

impl From<home::Error> for Error {
    // retain the originating tree admission failure
    fn from(error: home::Error) -> Self {
        Self::Tree(error)
    }
}

// route callbacks directly to the private tree without a second copy or event list
pub fn parse<'a>(
    tokens: &[Token<'a, &'a [Attribute<'a>]>],
    limits: Limits,
) -> Result<Tree<'a>, Error> {
    // publish only after the stack drains successfully and the tree sees terminal eof
    home::build_with(limits.tree, |builder| {
        // names and flags on close are for diagnostics, not handler ownership
        stack::dispatch(tokens, limits.stack, |callback| {
            let event = match callback {
                Callback::Open {
                    name, attributes, ..
                } => Event::Open { name, attributes },
                Callback::Close { .. } => Event::Close,
                Callback::Text(text) => Event::Text(text),
                Callback::Comment => Event::Comment,
                Callback::Directive => Event::Directive,
            };
            builder.accept(event).map_err(Error::from)
        })?;
        builder.accept(Event::Eof)?;
        Ok(())
    })
}

#[cfg(test)]
#[path = "html_formatter_postlexical_tests.rs"]
mod tests;
