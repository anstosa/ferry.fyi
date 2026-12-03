//! Bounded post-tokenization stack for the formatter's htmlparser2 10.1.0 HTML policy.
//! Names, text, and per-open payloads arrive prepared by a compatible tokenizer adapter.

use std::marker::PhantomData;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Token<'a, A = ()> {
    Name(&'a str),
    EndOpen { slash: bool, attributes: A },
    End(&'a str),
    Text(&'a str),
    Comment,
    Directive,
    Eof,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Callback<'a, A = ()> {
    Open {
        name: &'a str,
        implied: bool,
        attributes: A,
    },
    Close {
        name: &'a str,
        implied: bool,
    },
    Text(&'a str),
    Comment,
    Directive,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    pub tokens: usize,
    // names and decoded text only; the payload consumer bounds attributes
    pub input_bytes: usize,
    pub callbacks: usize,
    pub open_tags: usize,
    pub foreign_contexts: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    TokenLimit,
    InputLimit,
    CallbackLimit,
    OpenTagLimit,
    ForeignContextLimit,
    InvalidSequence,
    MissingEof,
    Allocation,
}

struct Stack<'a, A, F> {
    // the back is the current head in both of the reference's independent stacks
    tags: Vec<&'a str>,
    foreign: Vec<bool>,
    opening: Option<&'a str>,
    output: F,
    attributes: PhantomData<fn(A)>,
    limits: Limits,
}

impl<'a, A: Copy + Default, E: From<Error>, F: FnMut(Callback<'a, A>) -> Result<(), E>>
    Stack<'a, A, F>
{
    // apply the reference's initial ordinary-html context
    fn new(limits: Limits, output: F) -> Result<Self, Error> {
        // the default context is a real slot counted against the bound
        if limits.foreign_contexts == 0 {
            return Err(Error::ForeignContextLimit);
        }
        let mut foreign = Vec::new();
        foreign.try_reserve(1).map_err(|_| Error::Allocation)?;
        foreign.push(false);
        Ok(Self {
            tags: Vec::new(),
            foreign,
            opening: None,
            output,
            attributes: PhantomData,
            limits,
        })
    }

    // bound callbacks before relaying them to the next stage
    fn emit(&mut self, value: Callback<'a, A>) -> Result<(), E> {
        // count implied callbacks as well as explicit token outcomes
        self.limits.callbacks = self
            .limits
            .callbacks
            .checked_sub(1)
            .ok_or(Error::CallbackLimit)?;
        (self.output)(value)
    }

    // handle a recognized name before the lexical start tag is necessarily complete
    fn name(&mut self, name: &'a str) -> Result<(), E> {
        // checked token streams may not replace a still unfinished open
        if name.is_empty() || self.opening.is_some() {
            return Err(Error::InvalidSequence.into());
        }
        // implied closes remove only a contiguous run from the current head
        while self
            .tags
            .last()
            .is_some_and(|&head| implies_close(name, head))
        {
            let head = self.tags.pop().expect("open tag exists");
            self.emit(Callback::Close {
                name: head,
                implied: true,
            })?;
        }
        // void elements are announced without becoming open stack entries
        if !is_void(name) {
            // bound tag storage independently from accumulated foreign contexts
            if self.tags.len() == self.limits.open_tags {
                return Err(Error::OpenTagLimit.into());
            }
            self.tags.try_reserve(1).map_err(|_| Error::Allocation)?;
            self.tags.push(name);
            // only configured foreign or integration names push a context
            if let Some(context) = named_context(name) {
                // implied or self closes do not unwind this separate source policy
                if self.foreign.len() == self.limits.foreign_contexts {
                    return Err(Error::ForeignContextLimit.into());
                }
                self.foreign.try_reserve(1).map_err(|_| Error::Allocation)?;
                self.foreign.push(context);
            }
        }
        self.opening = Some(name);
        Ok(())
    }

    // publish a complete lexical open and apply the fixed html slash policy
    fn open_end(&mut self, slash: bool, implied: bool, attributes: A) -> Result<(), E> {
        let name = self.opening.take().ok_or(Error::InvalidSequence)?;
        self.emit(Callback::Open {
            name,
            implied,
            attributes,
        })?;
        // void closes are always implied on actual opening tokens
        if is_void(name) {
            return self.emit(Callback::Close {
                name,
                implied: true,
            });
        }
        // an empty context is false just as an absent reference head is false
        let foreign_slash = slash && self.foreign.last() == Some(&true);
        // synthetic p closes are explicit even if the opening was implied
        if implied || foreign_slash {
            self.tags.pop();
            self.emit(Callback::Close {
                name,
                implied: !implied,
            })?;
        }
        Ok(())
    }

    // close the nearest matching ancestor or apply the two named repair cases
    fn end(&mut self, name: &'a str) -> Result<(), E> {
        // an end-tag callback cannot terminate an unfinished lexical start tag
        if name.is_empty() || self.opening.is_some() {
            return Err(Error::InvalidSequence.into());
        }
        // named ends pop context even when no matching element is open
        if named_context(name).is_some() {
            self.foreign.pop();
        }
        // the ordinary close path ignores void names except the synthetic br pair
        if is_void(name) {
            // preserve the source handler's implied-open and explicit-close flags
            if name == "br" {
                self.emit(Callback::Open {
                    name,
                    implied: true,
                    attributes: A::default(),
                })?;
                self.emit(Callback::Close {
                    name,
                    implied: false,
                })?;
            }
            return Ok(());
        }
        // pop nearer descendants as implied, then mark the matching ancestor explicit
        if let Some(index) = self.tags.iter().rposition(|&open| open == name) {
            // every entry down to the matching ancestor must produce a callback
            while self.tags.len() > index {
                let head = self.tags.pop().expect("matching ancestor exists");
                self.emit(Callback::Close {
                    name: head,
                    implied: self.tags.len() != index,
                })?;
            }
        } else if name == "p" {
            self.name(name)?;
            self.open_end(false, true, A::default())?;
        }
        Ok(())
    }

    // finish even a recognized name whose start tag never completed
    fn finish(mut self) -> Result<(), E> {
        // eof reports remaining names without synthesizing their missing open callbacks
        while let Some(name) = self.tags.pop() {
            self.emit(Callback::Close {
                name,
                implied: true,
            })?;
        }
        Ok(())
    }
}

// apply only the installed default html-mode context names
fn named_context(name: &str) -> Option<bool> {
    match name {
        "svg" | "math" => Some(true),
        "mi" | "mo" | "mn" | "ms" | "mtext" | "annotation-xml" | "foreignobject" | "desc"
        | "title" => Some(false),
        _ => None,
    }
}

// recognize the exact provider-side reference list, including legacy void names
fn is_void(name: &str) -> bool {
    matches!(
        name,
        "area"
            | "base"
            | "basefont"
            | "br"
            | "col"
            | "command"
            | "embed"
            | "frame"
            | "hr"
            | "img"
            | "input"
            | "isindex"
            | "keygen"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

// apply only a current-head close relation, without html5 ancestor or table repair
fn implies_close(start: &str, head: &str) -> bool {
    match start {
        "tr" => matches!(head, "tr" | "th" | "td"),
        "th" => head == "th",
        "td" => matches!(head, "thead" | "th" | "td"),
        "body" => matches!(head, "head" | "link" | "script"),
        "li" => head == "li",
        "select" | "input" | "output" | "button" | "datalist" | "textarea" => matches!(
            head,
            "input" | "option" | "optgroup" | "select" | "button" | "datalist" | "textarea"
        ),
        "option" => head == "option",
        "optgroup" => matches!(head, "optgroup" | "option"),
        "dd" | "dt" => matches!(head, "dd" | "dt"),
        "rt" | "rp" => matches!(head, "rt" | "rp"),
        "tbody" | "tfoot" => matches!(head, "thead" | "tbody"),
        "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "address" | "article" | "aside"
        | "blockquote" | "details" | "div" | "dl" | "fieldset" | "figcaption" | "figure"
        | "footer" | "form" | "header" | "hr" | "main" | "nav" | "ol" | "pre" | "section"
        | "table" | "ul" => head == "p",
        _ => false,
    }
}

// stream bounded lexical input into a sink that holds its own unpublished result
pub fn dispatch<'a, A: Copy + Default, E: From<Error>>(
    tokens: &[Token<'a, A>],
    limits: Limits,
    output: impl FnMut(Callback<'a, A>) -> Result<(), E>,
) -> Result<(), E> {
    // even silent tokens count toward the work budget
    if tokens.len() > limits.tokens {
        return Err(Error::TokenLimit.into());
    }
    let (last, tokens) = tokens.split_last().ok_or(Error::MissingEof)?;
    // require an explicit terminal callback before publishing anything
    if !matches!(last, Token::Eof) {
        return Err(Error::MissingEof.into());
    }
    let mut state = Stack::new(limits, output)?;
    let mut input = limits.input_bytes;
    // borrow all names and text from the already bounded source adapter
    for &token in tokens {
        // count logical bytes of decoded text and name events
        if let Token::Name(text) | Token::End(text) | Token::Text(text) = token {
            input = input.checked_sub(text.len()).ok_or(Error::InputLimit)?;
        }
        match token {
            Token::Name(name) => state.name(name)?,
            Token::EndOpen { slash, attributes } => state.open_end(slash, false, attributes)?,
            Token::End(name) => state.end(name)?,
            // the reference can emit trailing text before eof for an unfinished slash tag
            Token::Text(text) => state.emit(Callback::Text(text))?,
            Token::Comment => state.emit(Callback::Comment)?,
            Token::Directive => state.emit(Callback::Directive)?,
            Token::Eof => return Err(Error::InvalidSequence.into()),
        }
    }
    state.finish()
}

// collect callbacks only for the standalone stack compatibility witness
pub fn replay<'a>(tokens: &[Token<'a>], limits: Limits) -> Result<Vec<Callback<'a>>, Error> {
    let mut callbacks = Vec::new();
    // store trace entries without committing a partial replay
    dispatch(tokens, limits, |value| {
        callbacks.try_reserve(1).map_err(|_| Error::Allocation)?;
        callbacks.push(value);
        Ok::<_, Error>(())
    })?;
    Ok(callbacks)
}

#[cfg(test)]
#[path = "html_text_stack_tests.rs"]
mod tests;
