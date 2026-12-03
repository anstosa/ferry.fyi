//! Interpolate ordinary already-decoded JSON values with JavaScript semantics.

use js_number_text::{AsciiNumber, number_to_string};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind<'a> {
    Null,
    Bool(bool),
    Number(f64),
    String(&'a str),
    Array,
    Object,
}

// expose ordinary json data without prototype objects or executable properties
pub trait Json {
    type Node: Copy;

    fn kind(&self, node: Self::Node) -> Kind<'_>;

    // read only an own field of a decoded object
    fn field(&self, node: Self::Node, name: &str) -> Option<Self::Node>;

    // expose the length only for a dense json array
    fn array_len(&self, node: Self::Node) -> Option<usize>;

    // read a present dense array element at its original index
    fn array_item(&self, node: Self::Node, index: usize) -> Option<Self::Node>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    pub bytes: usize,
    pub depth: usize,
    pub visits: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Uncoercible,
    ByteLimit,
    DepthLimit,
    VisitLimit,
    InvalidView,
    Allocation,
    Number(js_number_text::Error),
}

#[derive(Debug)]
pub enum Text<'a> {
    Borrowed(&'a str),
    Number(AsciiNumber),
    Joined(String),
}

impl Text<'_> {
    // lend text from either the input or the owned rendering
    pub fn as_str(&self) -> &str {
        match self {
            Self::Borrowed(text) => text,
            Self::Number(text) => text.as_str(),
            Self::Joined(text) => text,
        }
    }

    // move an already joined string rather than allocating it again
    pub fn into_owned(self) -> String {
        match self {
            Self::Borrowed(text) => text.to_owned(),
            Self::Number(text) => text.as_str().to_owned(),
            Self::Joined(text) => text,
        }
    }
}

// decode one nonarray value without allocating string storage
fn scalar<'a, J: Json>(json: &'a J, node: J::Node, kind: Kind<'a>) -> Result<Text<'a>, Error> {
    Ok(match kind {
        Kind::Null => Text::Borrowed("null"),
        Kind::Bool(true) => Text::Borrowed("true"),
        Kind::Bool(false) => Text::Borrowed("false"),
        Kind::String(text) => Text::Borrowed(text),
        Kind::Number(value) => Text::Number(number_to_string(value).map_err(Error::Number)?),
        Kind::Object => {
            // a json own toString is noncallable and valueOf cannot return a primitive
            if json.field(node, "toString").is_some() {
                return Err(Error::Uncoercible);
            }
            Text::Borrowed("[object Object]")
        }
        Kind::Array => return Err(Error::InvalidView),
    })
}

struct Frame<N> {
    array: N,
    count: usize,
    next: usize,
}

// initialize one dense array cursor without allocating
fn frame<J: Json>(json: &J, array: J::Node) -> Result<Frame<J::Node>, Error> {
    let count = json.array_len(array).ok_or(Error::InvalidView)?;
    Ok(Frame {
        array,
        count,
        next: 0,
    })
}

// bound the owned output before extending it
fn append(output: &mut String, piece: &str, max: usize) -> Result<(), Error> {
    // checking against remaining space also avoids integer overflow
    if piece.len() > max.saturating_sub(output.len()) {
        return Err(Error::ByteLimit);
    }
    output
        .try_reserve(piece.len())
        .map_err(|_| Error::Allocation)?;
    output.push_str(piece);
    Ok(())
}

// mirror comma join in depth-first element order and preserve each separator
fn join<J: Json>(json: &J, root: J::Node, limits: Limits) -> Result<String, Error> {
    // the root itself occupies one level but needs no stack allocation
    if limits.depth == 0 {
        return Err(Error::DepthLimit);
    }
    let mut current = frame(json, root)?;
    let mut ancestors = Vec::new();
    let mut output = String::new();
    let mut remaining = limits.visits - 1;
    // rule out unbounded work even when every nested value contributes no text
    loop {
        // an exhausted child adds no trailing separators
        if current.next == current.count {
            // an exhausted root completes the conversion
            let Some(parent) = ancestors.pop() else {
                return Ok(output);
            };
            current = parent;
            continue;
        }
        remaining = remaining.checked_sub(1).ok_or(Error::VisitLimit)?;
        let index = current.next;
        current.next += 1;
        let node = json
            .array_item(current.array, index)
            .ok_or(Error::InvalidView)?;
        // each separator belongs to its containing array, including null entries
        if index > 0 {
            append(&mut output, ",", limits.bytes)?;
        }
        match json.kind(node) {
            Kind::Null => {}
            Kind::Array => {
                // only nested arrays need to save a parent cursor
                if ancestors.len() + 1 == limits.depth {
                    return Err(Error::DepthLimit);
                }
                let child = frame(json, node)?;
                ancestors.try_reserve(1).map_err(|_| Error::Allocation)?;
                ancestors.push(std::mem::replace(&mut current, child));
            }
            kind => append(
                &mut output,
                scalar(json, node, kind)?.as_str(),
                limits.bytes,
            )?,
        }
    }
}

// convert a json value or a missing field into its text representation
pub fn coerce<J: Json>(json: &J, node: Option<J::Node>, limits: Limits) -> Result<Text<'_>, Error> {
    // count the initial node or missing value as one observation
    if limits.visits == 0 {
        return Err(Error::VisitLimit);
    }
    let output = match node {
        None => Text::Borrowed("undefined"),
        Some(node) => match json.kind(node) {
            Kind::Array => Text::Joined(join(json, node, limits)?),
            kind => scalar(json, node, kind)?,
        },
    };
    // apply the same output bound to borrowed and stack-backed forms
    if output.as_str().len() > limits.bytes {
        return Err(Error::ByteLimit);
    }
    Ok(output)
}

#[cfg(test)]
#[path = "js_json_text_tests.rs"]
mod tests;
