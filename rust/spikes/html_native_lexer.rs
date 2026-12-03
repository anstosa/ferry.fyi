//! One-shot HTML-mode lexer for the ferry formatter, not a browser tree builder.
//! Event boundaries follow htmlparser2 10.1.0; ordinary slices retain the input bytes.

use std::{borrow::Cow, cmp::Ordering, ops::Range};

#[path = "html_lexer_entities.rs"]
mod entities;
#[path = "html_lexer_unicode.rs"]
mod unicode;

pub const REFERENCE_UTF16_LIMIT: usize = 1 << 24;
const SPECIALS: [&str; 5] = ["script", "style", "title", "textarea", "xmp"];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    pub input_bytes: usize,
    pub events: usize,
    pub attributes: usize,
    pub retained_bytes: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InputLimit,
    ReferenceLimit,
    EventLimit,
    AttributeLimit,
    RetainedLimit,
    Allocation,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Attribute<'a> {
    pub name: Cow<'a, str>,
    pub value: Cow<'a, str>,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Event<'a> {
    Name(Cow<'a, str>),
    End(Cow<'a, str>),
    EndOpen {
        slash: bool,
        attributes: Range<usize>,
    },
    Text(Cow<'a, str>),
    Comment,
    Directive,
    Eof,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Lexed<'a> {
    events: Vec<Event<'a>>,
    attributes: Vec<Attribute<'a>>,
}

impl<'a> Lexed<'a> {
    // expose only complete lexical events in the converter's order
    pub fn events(&self) -> &[Event<'a>] {
        &self.events
    }

    // keep effective attributes in one flat, read-only arena
    pub fn attributes(&self) -> &[Attribute<'a>] {
        &self.attributes
    }
}

struct Candidate<'a> {
    attr: Attribute<'a>,
    ordinal: usize,
    numeric_key: Option<u32>,
}

struct Lexer<'a> {
    input: &'a str,
    bytes: &'a [u8],
    limits: Limits,
    result: Lexed<'a>,
    scratch: Vec<Candidate<'a>>,
}

// match only the five ASCII whitespace characters accepted inside lexical tags
fn tag_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n' | b'\x0c')
}

// slash ends an opening name but not a closing name
fn name_end(byte: u8) -> bool {
    byte == b'/' || byte == b'>' || tag_space(byte)
}

// decode only JavaScript own-property enumeration's canonical array-index keys
fn numeric_key(name: &str) -> Option<u32> {
    // reject leading zeroes plus sign and the array-index sentinel
    if name.is_empty()
        || (name.len() > 1 && name.starts_with('0'))
        || !name.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    name.parse().ok().filter(|&key| key != u32::MAX)
}

// preserve proven in-place input slices when normalization makes no change
fn lowered(raw: &str, remaining: usize) -> Result<Cow<'_, str>, Error> {
    // mixed-case unicode names use the full contextual string mapping
    if !raw.is_ascii() {
        return unicode_lowered(raw, remaining);
    }
    // ascii case conversion preserves byte length
    if raw.len() > remaining {
        return Err(Error::RetainedLimit);
    }
    // borrowed ascii is the frequent case for canonical tags and attributes
    if !raw.bytes().any(|b| b.is_ascii_uppercase()) {
        return Ok(Cow::Borrowed(raw));
    }
    let mut lower = String::new();
    lower
        .try_reserve_exact(raw.len())
        .map_err(|_| Error::Allocation)?;
    lower.push_str(raw);
    lower.make_ascii_lowercase();
    Ok(Cow::Owned(lower))
}

// lowercase without allocating a name's unbounded intermediate expansion
fn unicode_lowered(raw: &str, mut remaining: usize) -> Result<Cow<'_, str>, Error> {
    let has_sigma = raw.contains('\u{3a3}');
    let mut was_cased = false;
    let mut significant = raw
        .char_indices()
        .filter(|&(_, ch)| !unicode::case_ignorable(ch))
        .peekable();
    let mut result = None::<String>;
    // keep the input borrow until the first differing scalar
    for (at, ch) in raw.char_indices() {
        let mut source = ch;
        // unicode's default final-sigma rule ignores case-ignorable neighbors
        if ch == '\u{3a3}' && was_cased {
            // this cursor moves only forward, even for adjacent sigma characters
            while significant.peek().is_some_and(|&(offset, _)| offset <= at) {
                significant.next();
            }
            if !significant
                .peek()
                .is_some_and(|&(_, next)| unicode::cased(next))
            {
                source = '\u{3c2}';
            }
        }
        // update left context from the original string, not its lowercased output
        if has_sigma && !unicode::case_ignorable(ch) {
            was_cased = unicode::cased(ch);
        }
        let mut mapped = source.to_lowercase();
        let first = mapped.next().expect("every scalar has a lowercase mapping");
        // no work is retained before the first actual change
        if result.is_none() && first == ch && mapped.len() == 0 {
            continue;
        }
        let output = match &mut result {
            Some(output) => output,
            None => {
                let mut prefix = String::new();
                append(&mut prefix, &raw[..at], &mut remaining)?;
                result.insert(prefix)
            }
        };
        let mut scratch = [0; 4];
        // charge each emitted scalar before appending it to the only allocation
        for part in std::iter::once(first).chain(mapped) {
            append(output, part.encode_utf8(&mut scratch), &mut remaining)?;
        }
    }
    match result {
        Some(result) => Ok(Cow::Owned(result)),
        None if raw.len() > remaining => Err(Error::RetainedLimit),
        None => Ok(Cow::Borrowed(raw)),
    }
}

// append a bounded decoded fragment to an attribute value
fn append(output: &mut String, piece: &str, remaining: &mut usize) -> Result<(), Error> {
    *remaining = remaining
        .checked_sub(piece.len())
        .ok_or(Error::RetainedLimit)?;
    output
        .try_reserve(piece.len())
        .map_err(|_| Error::Allocation)?;
    output.push_str(piece);
    Ok(())
}

// match the current converter's one-shot input and keep partial allocations private
pub fn tokenize(input: &str, limits: Limits) -> Result<Lexed<'_>, Error> {
    // avoid scanning oversized admitted input and keep reference truncation explicit
    if input.len() > limits.input_bytes {
        return Err(Error::InputLimit);
    }
    // byte length is already an upper bound on utf-16 length for ordinary inputs
    if input.len() > REFERENCE_UTF16_LIMIT
        && input.encode_utf16().take(REFERENCE_UTF16_LIMIT + 1).count() > REFERENCE_UTF16_LIMIT
    {
        return Err(Error::ReferenceLimit);
    }
    Lexer {
        input,
        bytes: input.as_bytes(),
        limits,
        result: Lexed {
            events: Vec::new(),
            attributes: Vec::new(),
        },
        scratch: Vec::new(),
    }
    .run()
}

impl<'a> Lexer<'a> {
    // find ascii delimiters without chopping a valid codepoint at a result boundary
    fn seek(&self, start: usize, predicate: impl FnMut(u8) -> bool) -> usize {
        self.bytes[start..]
            .iter()
            .copied()
            .position(predicate)
            .map_or(self.bytes.len(), |relative| start + relative)
    }

    // count decoded and borrowed effective data before retaining it
    fn charge(&mut self, size: usize) -> Result<(), Error> {
        self.limits.retained_bytes = self
            .limits
            .retained_bytes
            .checked_sub(size)
            .ok_or(Error::RetainedLimit)?;
        Ok(())
    }

    // append exactly one observable event inside the transaction
    fn emit(&mut self, event: Event<'a>) -> Result<(), Error> {
        self.limits.events = self.limits.events.checked_sub(1).ok_or(Error::EventLimit)?;
        self.result
            .events
            .try_reserve(1)
            .map_err(|_| Error::Allocation)?;
        self.result.events.push(event);
        Ok(())
    }

    // omitting empty text runs matches the one-shot tokenizer boundary
    fn text(&mut self, lo: usize, hi: usize) -> Result<(), Error> {
        // empty sections do not trigger a callback
        if lo < hi {
            self.charge(hi - lo)?;
            self.emit(Event::Text(Cow::Borrowed(&self.input[lo..hi])))?;
        }
        Ok(())
    }

    // emit one decoded scalar rather than coalescing parser callbacks in the lexer
    fn scalar(&mut self, value: char) -> Result<(), Error> {
        let mut buff = [0; 4];
        let raw = value.encode_utf8(&mut buff);
        self.charge(raw.len())?;
        let mut text = String::new();
        text.try_reserve_exact(raw.len())
            .map_err(|_| Error::Allocation)?;
        text.push_str(raw);
        self.emit(Event::Text(Cow::Owned(text)))
    }

    // reproduce the terminal JS negative slice after a slash or announced close
    fn last_unit(&mut self) -> Result<(), Error> {
        // a lone low surrogate is observed as replacement in a utf-8 result
        let Some((index, last)) = self.input.char_indices().next_back() else {
            return Ok(());
        };
        if last.len_utf16() == 2 {
            return self.scalar('\u{fffd}');
        }
        self.text(index, self.bytes.len())
    }

    // split runs exactly where the reference announces each decoded entity
    fn text_entity(&mut self, section: &mut usize, amp: usize) -> Result<usize, Error> {
        let Some(decoded) = entities::decode(&self.input[amp + 1..], false) else {
            return Ok(amp + 1);
        };
        self.text(*section, amp)?;
        self.scalar(decoded.first)?;
        // the reference emits each member of a two-codepoint expansion separately
        if let Some(second) = decoded.second {
            self.scalar(second)?;
        }
        let next = amp + 1 + decoded.consumed;
        *section = next;
        Ok(next)
    }

    // decode effective attribute bytes only after the reference's quote boundary
    fn attribute_value(&self, range: Range<usize>, budget: usize) -> Result<Cow<'a, str>, Error> {
        let raw = &self.input[range.clone()];
        // the real entity decoder sees the ASCII quote or unquoted terminator, not EOF
        let with_end = &self.input[range.start..=range.end];
        let mut at = 0;
        let mut section = 0;
        let mut output = None::<String>;
        let mut remaining = budget;
        // retain a borrow if no ampersand reaches the attribute decoder's valid set
        while let Some(relative) = raw.as_bytes()[at..].iter().position(|&b| b == b'&') {
            let amp = at + relative;
            at = amp + 1;
            let Some(decoded) = entities::decode(&with_end[at..], true) else {
                continue;
            };
            let out = output.get_or_insert_with(String::new);
            append(out, &raw[section..amp], &mut remaining)?;
            let mut buff = [0; 4];
            append(out, decoded.first.encode_utf8(&mut buff), &mut remaining)?;
            // preserve both members of an attribute expansion in order
            if let Some(second) = decoded.second {
                append(out, second.encode_utf8(&mut buff), &mut remaining)?;
            }
            at += decoded.consumed;
            section = at;
        }
        // count the ordinary tail alongside decoded scalars
        if let Some(mut out) = output {
            append(&mut out, &raw[section..], &mut remaining)?;
            Ok(Cow::Owned(out))
        } else {
            Ok(Cow::Borrowed(raw))
        }
    }

    // retain all completed attribute work under bounds before selecting winners
    fn attribute(&mut self, name: &'a str, raw: Option<Range<usize>>) -> Result<(), Error> {
        self.limits.attributes = self
            .limits
            .attributes
            .checked_sub(1)
            .ok_or(Error::AttributeLimit)?;
        let name = lowered(name, self.limits.retained_bytes)?;
        self.charge(name.len())?;
        let value = match raw {
            Some(range) => self.attribute_value(range, self.limits.retained_bytes)?,
            None => Cow::Borrowed(""),
        };
        self.charge(value.len())?;
        // assigning a string to the inherited __proto__ setter produces no own entry
        if name == "__proto__" {
            return Ok(());
        }
        self.scratch.try_reserve(1).map_err(|_| Error::Allocation)?;
        let numeric_key = numeric_key(&name);
        self.scratch.push(Candidate {
            attr: Attribute { name, value },
            ordinal: self.scratch.len(),
            numeric_key,
        });
        Ok(())
    }

    // keep first normalized attributes and place numeric keys before ordinary keys
    fn open_end(&mut self, slash: bool) -> Result<(), Error> {
        // unstable sort is sufficient because the lexical ordinal breaks name ties
        if self.scratch.len() > 1 {
            self.scratch.sort_unstable_by(|a, b| {
                a.attr
                    .name
                    .cmp(&b.attr.name)
                    .then(a.ordinal.cmp(&b.ordinal))
            });
            self.scratch
                .dedup_by(|later, earlier| later.attr.name == earlier.attr.name);
            self.scratch
                .sort_unstable_by(|a, b| match (a.numeric_key, b.numeric_key) {
                    (Some(a), Some(b)) => a.cmp(&b),
                    (Some(_), None) => Ordering::Less,
                    (None, Some(_)) => Ordering::Greater,
                    (None, None) => a.ordinal.cmp(&b.ordinal),
                });
        }
        let start = self.result.attributes.len();
        self.result
            .attributes
            .try_reserve(self.scratch.len())
            .map_err(|_| Error::Allocation)?;
        self.result
            .attributes
            .extend(self.scratch.drain(..).map(|candidate| candidate.attr));
        self.emit(Event::EndOpen {
            slash,
            attributes: start..self.result.attributes.len(),
        })
    }

    // distinguish incomplete openings from the tokenizer's recognized name callback
    fn opening(&mut self, start: usize) -> Result<(usize, Option<&'static str>), Error> {
        let end = self.seek(start + 1, name_end);
        let raw = &self.input[start..end];
        let special = SPECIALS
            .into_iter()
            .find(|special| raw.eq_ignore_ascii_case(special));
        // partial special prefixes use a different reference EOF state
        if end == self.bytes.len() {
            if SPECIALS.into_iter().any(|special| {
                special
                    .get(..raw.len())
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case(raw))
            }) {
                self.text(start, end)?;
            }
            return Ok((end, None));
        }
        let name = lowered(raw, self.limits.retained_bytes)?;
        self.charge(name.len())?;
        self.emit(Event::Name(name))?;
        let mut at = end;
        // parse one completed attribute at a time before the opening delimiter
        while at < self.bytes.len() {
            at = self.seek(at, |b| !tag_space(b));
            let Some(&byte) = self.bytes.get(at) else {
                break;
            };
            match byte {
                b'>' => {
                    self.open_end(false)?;
                    return Ok((at + 1, special));
                }
                b'/' => {
                    at = self.seek(at + 1, |b| !tag_space(b));
                    match self.bytes.get(at) {
                        Some(b'>') => {
                            self.open_end(true)?;
                            return Ok((at + 1, None));
                        }
                        None => {
                            self.last_unit()?;
                            break;
                        }
                        _ => continue,
                    }
                }
                _ => {}
            }
            // the initial character belongs to the name even when it is an equal sign
            let name = at;
            let name_end = self.seek(at + 1, |b| b == b'=' || name_end(b));
            at = self.seek(name_end, |b| !tag_space(b));
            match self.bytes.get(at) {
                None => break,
                Some(b'=') => {
                    at = self.seek(at + 1, |b| !tag_space(b));
                    let Some(&first) = self.bytes.get(at) else {
                        break;
                    };
                    let (start, end, next) = if matches!(first, b'\'' | b'"') {
                        let end = self.seek(at + 1, |b| b == first);
                        (at + 1, end, end.saturating_add(1))
                    } else {
                        let end = self.seek(at, |b| tag_space(b) || b == b'>');
                        (at, end, end)
                    };
                    // no attribute completion callback arrives at eof inside a value
                    if end == self.bytes.len() {
                        break;
                    }
                    self.attribute(&self.input[name..name_end], Some(start..end))?;
                    at = next;
                }
                _ => self.attribute(&self.input[name..name_end], None)?,
            }
        }
        Ok((self.bytes.len(), None))
    }

    // close at whitespace or gt, including a recognized name before terminal junk
    fn closing(&mut self, from: usize) -> Result<usize, Error> {
        let end = self.seek(from + 1, |b| b == b'>' || tag_space(b));
        // an entirely unfinished closing name emits nothing
        if end == self.bytes.len() {
            return Ok(end);
        }
        self.announce_close(from, end)
    }

    // publish the exact closing name and skip all residual syntax until gt
    fn announce_close(&mut self, from: usize, end: usize) -> Result<usize, Error> {
        let name = lowered(&self.input[from..end], self.limits.retained_bytes)?;
        self.charge(name.len())?;
        self.emit(Event::End(name))?;
        let gt = self.seek(end, |b| b == b'>');
        // the reference's after-close state preserves the final js code unit at eof
        if gt == self.bytes.len() {
            self.last_unit()?;
            Ok(gt)
        } else {
            Ok(gt + 1)
        }
    }

    // track the installed special end sequence, with title-only entity decoding
    fn special(&mut self, mut at: usize, name: &str) -> Result<usize, Error> {
        let mut section = at;
        let mut matched = 0;
        let end_len = name.len() + 2;
        let decode = name == "title";
        // match the special end state exactly rather than recognizing general tags here
        while let Some(&byte) = self.bytes.get(at) {
            if matched == end_len {
                // special closing names do not end at slash
                if byte == b'>' || tag_space(byte) {
                    let start = at - end_len;
                    self.text(section, start)?;
                    return self.announce_close(start + 2, at);
                }
                matched = 0;
            }
            let expected = match matched {
                0 => b'<',
                1 => b'/',
                _ => name.as_bytes()[matched - 2],
            };
            if byte.to_ascii_lowercase() == expected {
                matched += 1;
                at += 1;
            } else if matched != 0 {
                // a partial name mismatch consumes this byte without decoding an ampersand
                matched = usize::from(byte == b'<');
                at += 1;
            } else if decode && byte == b'&' {
                at = self.text_entity(&mut section, at)?;
            } else if decode {
                at = self.seek(at + 1, |b| b == b'<' || b == b'&');
            } else {
                at = self.seek(at + 1, |b| b == b'<');
            }
        }
        self.text(section, at)?;
        Ok(at)
    }

    // close a comment or cdata sequence, retaining only its opaque boundary
    fn comment_like(
        &mut self,
        start: usize,
        repeated: u8,
        mut matched: usize,
    ) -> Result<usize, Error> {
        let mut at = start;
        // runs longer than the two delimiter bytes keep their final match
        while let Some(&byte) = self.bytes.get(at) {
            if byte == b'>' && matched == 2 {
                self.emit(Event::Comment)?;
                return Ok(at + 1);
            }
            if byte == repeated {
                matched = (matched + 1).min(2);
                at += 1;
            } else {
                matched = 0;
                at = self.seek(at + 1, |b| b == repeated);
            }
        }
        // an unterminated comment with a nonempty section is still an opaque node
        if at > start {
            self.emit(Event::Comment)?;
        }
        Ok(at)
    }

    // handle a declaration, instruction or bogus close with its original eof tail
    fn opaque(&mut self, section: usize, from: usize, event: Event<'a>) -> Result<usize, Error> {
        let gt = self.seek(from, |b| b == b'>');
        if gt == self.bytes.len() {
            self.text(section, gt)?;
            Ok(gt)
        } else {
            self.emit(event)?;
            Ok(gt + 1)
        }
    }

    // choose opaque syntax using the reference's first transition and reconsume rules
    fn declaration(&mut self, from: usize) -> Result<usize, Error> {
        let Some(&byte) = self.bytes.get(from) else {
            return Ok(from);
        };
        let next = from + 1;
        match byte {
            b'-' if self.bytes.get(next) == Some(&b'-') => self.comment_like(next + 1, b'-', 2),
            b'-' if next < self.bytes.len() => self.opaque(from, next + 1, Event::Directive),
            b'[' => {
                // partial cdata prefixes remain text on eof; mismatched bytes are reconsumed
                let mut at = next;
                for expect in b"CDATA[" {
                    match self.bytes.get(at) {
                        Some(actual) if actual == expect => at += 1,
                        _ => return self.opaque(from, at, Event::Directive),
                    }
                }
                self.comment_like(at, b']', 0)
            }
            _ => self.opaque(from, next, Event::Directive),
        }
    }

    // drive text and markup from one valid utf-8 source without browser repair
    fn run(mut self) -> Result<Lexed<'a>, Error> {
        let mut at = 0;
        let mut section = 0;
        // only ascii markup delimiters interrupt ordinary borrowed runs
        while at < self.bytes.len() {
            at = self.seek(at, |b| b == b'<' || b == b'&');
            match self.bytes.get(at) {
                Some(b'&') => at = self.text_entity(&mut section, at)?,
                Some(b'<') => {
                    self.text(section, at)?;
                    section = at;
                    at += 1;
                    match self.bytes.get(at) {
                        Some(b'!') => at = self.declaration(at + 1)?,
                        Some(b'?') => at = self.opaque(at + 1, at + 1, Event::Directive)?,
                        Some(&byte) if byte.is_ascii_alphabetic() => {
                            let (next, special) = self.opening(at)?;
                            at = next;
                            // recognized raw-text elements own their entire content lexically
                            if let Some(name) = special {
                                at = self.special(at, name)?;
                            }
                        }
                        Some(b'/') => {
                            at = self.seek(at + 1, |b| !tag_space(b));
                            match self.bytes.get(at) {
                                Some(b'>') => {
                                    // an empty close remains inside the same text section
                                    at += 1;
                                    continue;
                                }
                                Some(&first) if first.is_ascii_alphabetic() => {
                                    at = self.closing(at)?
                                }
                                Some(_) => at = self.opaque(at, at + 1, Event::Comment)?,
                                None => break,
                            }
                        }
                        // resume text at this byte without discarding the preceding lt
                        _ => continue,
                    }
                    section = at;
                }
                _ => break,
            }
        }
        self.text(section, self.bytes.len())?;
        self.emit(Event::Eof)?;
        Ok(self.result)
    }
}

#[cfg(test)]
#[path = "html_native_lexer_tests.rs"]
mod tests;
