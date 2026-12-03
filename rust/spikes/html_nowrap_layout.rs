//! Bounded no-wrap layout for already selected formatter events.
//! This does not parse HTML, select tags, or assign a production limit.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Collapse,
    Snapshot,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event<'a> {
    Inline(&'a str),
    UpperInline(&'a str),
    JoinedInline(&'a [&'a str]),
    Literal(&'a str),
    Break,
    Open { leading: usize, pre: bool },
    Close { trailing: usize },
    CloseQuote { trailing: usize },
    CloseList { trailing: usize },
    CloseListItem { prefix: &'a str, width: usize },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    pub events: usize,
    pub input_bytes: usize,
    pub output_bytes: usize,
    pub depth: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    EventLimit,
    InputLimit,
    PartLimit,
    OutputLimit,
    DepthLimit,
    Unbalanced,
    Allocation,
}

#[derive(Default)]
struct Frame {
    text: String,
    pre: bool,
    leading: usize,
    pending_gap: usize,
    pending_space: bool,
    line_has_word: bool,
}

impl Frame {
    // preserve literal preformatted bytes or collapse the selected html whitespace
    fn inline(
        &mut self,
        value: &str,
        keep_lf: bool,
        uppercase: bool,
        budget: &mut usize,
    ) -> Result<bool, Error> {
        // preformatted frames receive the original bytes unchanged
        if self.pre {
            append(&mut self.text, value, budget)?;
            return Ok(false);
        }
        let space = |ch| layout_space(ch, keep_lf);
        // an empty inline event or pure space after a block introduces no content
        if value.is_empty() || (self.pending_gap != 0 && value.chars().all(space)) {
            return Ok(false);
        }
        // in preserve mode a newline-only event leaves the stashed block gap intact
        if keep_lf && value.contains('\n') && value.chars().all(|ch| ch == '\n' || space(ch)) {
            self.newlines(value.bytes().filter(|&byte| byte == b'\n').count(), budget)?;
            return Ok(false);
        }
        self.flush_gap(budget)?;
        let first_space = self.pending_space || value.starts_with(space);
        let mut any = false;
        let mut has_word = false;
        let mut rest = value;
        // scan words and explicit line feeds without allocating a list of words
        while let Some(start) = rest.find(|ch| !space(ch)) {
            rest = &rest[start..];
            // preserved line feeds are events, not words
            if keep_lf && rest.starts_with('\n') {
                self.newlines(1, budget)?;
                rest = &rest[1..];
            } else {
                let end = rest
                    .find(|ch| space(ch) || (keep_lf && ch == '\n'))
                    .unwrap_or(rest.len());
                self.word(&rest[..end], any || first_space, uppercase, budget)?;
                has_word = true;
                rest = &rest[end..];
            }
            any = true;
        }
        self.pending_space = (!any && self.pending_space) || value.ends_with(space);
        Ok(has_word)
    }

    // preserve whitespace in literal spans while keeping prior inline separation
    fn literal(&mut self, value: &str, budget: &mut usize) -> Result<(), Error> {
        // literal and ordinary inline events keep identical bytes in pre blocks
        if self.pre {
            return append(&mut self.text, value, budget);
        }
        // an empty literal does not consume any pending separation
        if value.is_empty() {
            return Ok(());
        }
        self.flush_gap(budget)?;
        let mut first = true;
        // a literal splits only on lf in either application mode
        for chunk in value.split_inclusive('\n') {
            // a preserved lf belongs in the output even when there is no literal word
            if let Some(word) = chunk.strip_suffix('\n') {
                // a leading lf must not emit the stashed space
                if !word.is_empty() {
                    self.word(word, first && self.pending_space, false, budget)?;
                }
                self.newlines(1, budget)?;
            } else {
                self.word(chunk, first && self.pending_space, false, budget)?;
            }
            first = false;
        }
        self.pending_space = false;
        Ok(())
    }

    // delay block separation until content that consumes it arrives
    fn flush_gap(&mut self, budget: &mut usize) -> Result<(), Error> {
        let gap = std::mem::take(&mut self.pending_gap);
        self.newlines(gap, budget)
    }

    // do not create a separator before the first word of the current inline run
    fn word(
        &mut self,
        value: &str,
        space: bool,
        uppercase: bool,
        budget: &mut usize,
    ) -> Result<(), Error> {
        // adjacent inline chunks will otherwise continue the same word
        if self.line_has_word && space {
            append(&mut self.text, " ", budget)?;
        }
        // uppercase default headings without building a transformed intermediate word
        if !uppercase {
            append(&mut self.text, value, budget)?;
        } else if value.is_ascii() {
            charge(&mut self.text, value.len(), budget)?;
            self.text.extend(
                value
                    .bytes()
                    .map(|byte| char::from(byte.to_ascii_uppercase())),
            );
        } else {
            // keep expansions such as sharp s and ligatures within the byte budget
            for ch in value.chars().flat_map(char::to_uppercase) {
                charge(&mut self.text, ch.len_utf8(), budget)?;
                self.text.push(ch);
            }
        }
        self.line_has_word = true;
        Ok(())
    }

    // preserve explicit line feeds without materializing an intermediate string
    fn newlines(&mut self, count: usize, budget: &mut usize) -> Result<(), Error> {
        // a zero gap does not reset the current inline line
        if count != 0 {
            charge(&mut self.text, count, budget)?;
            self.text.extend(std::iter::repeat_n('\n', count));
            self.line_has_word = false;
        }
        Ok(())
    }

    // merge using the maximum adjacent block separation and keep trailing gap stashed
    fn merge(&mut self, child: Frame, trailing: usize, budget: &mut usize) -> Result<(), Error> {
        let gap = self.pending_gap.max(child.leading);
        // transfer the allocation when the parent contains no text yet
        if self.text.is_empty() {
            self.text = child.text;
            self.leading = gap;
        } else {
            self.newlines(gap, budget)?;
            self.text
                .try_reserve(child.text.len())
                .map_err(|_| Error::Allocation)?;
            self.text.push_str(&child.text);
        }
        self.line_has_word = false;
        self.pending_gap = child.pending_gap.max(trailing);
        Ok(())
    }

    // apply the default quote transform after formatting all its descendants
    fn quote(&mut self, budget: &mut usize) -> Result<(), Error> {
        let trimmed = self.text.trim_matches('\n');
        let lines = trimmed.bytes().filter(|&byte| byte == b'\n').count() + 1;
        let size = lines
            .checked_mul(2)
            .and_then(|prefixes| trimmed.len().checked_add(prefixes))
            .ok_or(Error::OutputLimit)?;
        // only the replacement survives; any removed edge feeds release budget
        *budget += self.text.len();
        let mut quoted = String::new();
        charge(&mut quoted, size, budget)?;
        // even an empty quote has the installed formatter's single prefix
        for (index, line) in trimmed.split('\n').enumerate() {
            // join prefixes exactly once between lines
            if index != 0 {
                quoted.push('\n');
            }
            quoted.push_str("> ");
            quoted.push_str(line);
        }
        self.text = quoted;
        Ok(())
    }

    // align the item marker and indent every subsequent source line
    fn list_item(&mut self, prefix: &str, width: usize, budget: &mut usize) -> Result<(), Error> {
        let prefix_width = prefix.encode_utf16().count();
        let width = width.max(prefix_width);
        // avoid scanning and reallocating a row with no marker or column
        if width == 0 {
            return Ok(());
        }
        let pad = width - prefix_width;
        let newlines = self.text.bytes().filter(|&byte| byte == b'\n').count();
        let size = newlines
            .checked_mul(width)
            .and_then(|indent| indent.checked_add(pad))
            .and_then(|spaces| spaces.checked_add(prefix.len()))
            .and_then(|prefixes| prefixes.checked_add(self.text.len()))
            .ok_or(Error::OutputLimit)?;
        *budget += self.text.len();
        let mut aligned = String::new();
        charge(&mut aligned, size, budget)?;
        aligned.push_str(prefix);
        aligned.extend(std::iter::repeat_n(' ', pad));
        // terminal line feeds keep padding for the final empty row
        for (index, line) in self.text.split('\n').enumerate() {
            // only continuation lines receive the full column width
            if index != 0 {
                aligned.push('\n');
                aligned.extend(std::iter::repeat_n(' ', width));
            }
            aligned.push_str(line);
        }
        self.text = aligned;
        Ok(())
    }
}

// use the converter whitespace alphabet rather than unicode general whitespace
fn layout_space(ch: char, keep_lf: bool) -> bool {
    matches!(ch, ' ' | '\t' | '\r' | '\u{000c}' | '\u{200b}') || (!keep_lf && ch == '\n')
}

// match ecmascript whitespace for snapshot trim, list filtering and number coercion
pub fn ecma_space(ch: char) -> bool {
    matches!(ch, '\u{0009}'..='\u{000d}' | ' ' | '\u{00a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}'
        | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}')
}

// count newly retained bytes across all live frames before growing storage
fn charge(text: &mut String, size: usize, budget: &mut usize) -> Result<(), Error> {
    // fit logical output regardless of how many nested blocks are active
    if size > *budget {
        return Err(Error::OutputLimit);
    }
    text.try_reserve(size).map_err(|_| Error::Allocation)?;
    *budget -= size;
    Ok(())
}

// append one borrowed value only after successful admission
fn append(text: &mut String, value: &str, budget: &mut usize) -> Result<(), Error> {
    charge(text, value.len(), budget)?;
    text.push_str(value);
    Ok(())
}

pub struct Layout {
    frames: Vec<Frame>,
    mode: Mode,
    limits: Limits,
    rejected: Option<Error>,
}

impl Layout {
    // create a private output transaction for streamed formatter events
    pub fn new(mode: Mode, limits: Limits) -> Result<Self, Error> {
        let mut frames = Vec::new();
        frames.try_reserve(1).map_err(|_| Error::Allocation)?;
        frames.push(Frame::default());
        Ok(Self {
            frames,
            mode,
            limits,
            rejected: None,
        })
    }

    // report whether inline words reached the reference's word-transform stage
    pub fn accept(&mut self, event: Event<'_>) -> Result<bool, Error> {
        // an ignored earlier rejection still prevents publication
        if let Some(error) = self.rejected {
            return Err(error);
        }
        let result = self.apply(event);
        // retain the first error even when a producer attempts another event
        if let Err(error) = result {
            self.rejected = Some(error);
        }
        result
    }

    // admit one callback and its bytes before updating any frame
    fn apply(&mut self, event: Event<'_>) -> Result<bool, Error> {
        let l = &mut self.limits;
        l.events = l.events.checked_sub(1).ok_or(Error::EventLimit)?;
        let frame = self.frames.last_mut().expect("root frame stays open");
        match event {
            Event::Inline(value) | Event::UpperInline(value) => {
                l.input_bytes = l
                    .input_bytes
                    .checked_sub(value.len())
                    .ok_or(Error::InputLimit)?;
                return frame.inline(
                    value,
                    self.mode == Mode::Snapshot,
                    matches!(event, Event::UpperInline(_)),
                    &mut l.output_bytes,
                );
            }
            Event::JoinedInline(parts) => {
                // a default link or image needs at most four combined fragments
                if parts.len() > 4 {
                    return Err(Error::PartLimit);
                }
                let size = parts.iter().try_fold(0usize, |size, part| {
                    size.checked_add(part.len()).ok_or(Error::InputLimit)
                })?;
                l.input_bytes = l.input_bytes.checked_sub(size).ok_or(Error::InputLimit)?;
                // a single borrowed fragment needs no temporary join buffer
                if let [value] = parts {
                    frame.inline(
                        value,
                        self.mode == Mode::Snapshot,
                        false,
                        &mut l.output_bytes,
                    )?;
                } else {
                    let mut joined = String::new();
                    joined
                        .try_reserve_exact(size)
                        .map_err(|_| Error::Allocation)?;
                    // keep the parts in one parser-equivalent addinline call
                    for part in parts {
                        joined.push_str(part);
                    }
                    frame.inline(
                        &joined,
                        self.mode == Mode::Snapshot,
                        false,
                        &mut l.output_bytes,
                    )?;
                }
            }
            Event::Literal(value) => {
                l.input_bytes = l
                    .input_bytes
                    .checked_sub(value.len())
                    .ok_or(Error::InputLimit)?;
                frame.literal(value, &mut l.output_bytes)?;
            }
            Event::Break => frame.newlines(1, &mut l.output_bytes)?,
            Event::Open { leading, pre } => {
                let pre = pre || frame.pre;
                // count only nested frames toward the depth limit
                if self.frames.len() > l.depth {
                    return Err(Error::DepthLimit);
                }
                self.frames.try_reserve(1).map_err(|_| Error::Allocation)?;
                self.frames.push(Frame {
                    leading,
                    pre,
                    ..Frame::default()
                });
            }
            Event::Close { .. }
            | Event::CloseQuote { .. }
            | Event::CloseList { .. }
            | Event::CloseListItem { .. } => {
                // no event may close the permanent root
                if self.frames.len() == 1 {
                    return Err(Error::Unbalanced);
                }
                let mut child = self.frames.pop().expect("nested frame exists");
                // transform complete child bytes before the ordinary parent merge
                let trailing = match event {
                    Event::Close { trailing } => trailing,
                    Event::CloseQuote { trailing } => {
                        child.quote(&mut l.output_bytes)?;
                        trailing
                    }
                    Event::CloseListItem { prefix, width } => {
                        child.list_item(prefix, width, &mut l.output_bytes)?;
                        1
                    }
                    Event::CloseList { trailing } => {
                        // unlike an ordinary block, a completely empty list has no effect
                        if child.text.is_empty() {
                            return Ok(false);
                        }
                        // row-local gaps do not escape the list's own trailing policy
                        child.pending_gap = 0;
                        trailing
                    }
                    _ => unreachable!("only frame close events can reach this branch"),
                };
                self.frames.last_mut().expect("parent exists").merge(
                    child,
                    trailing,
                    &mut l.output_bytes,
                )?;
            }
        }
        Ok(false)
    }

    // publish output only when every supplied event succeeded and all blocks closed
    pub fn finish(mut self) -> Result<String, Error> {
        // refuse to return even a balanced prefix after any earlier rejection
        if let Some(error) = self.rejected {
            return Err(error);
        }
        // require the one permanent root
        if self.frames.len() != 1 {
            return Err(Error::Unbalanced);
        }
        let mut text = self.frames.pop().expect("root frame exists").text;
        // only snapshot callers apply the final ecmascript whitespace trim
        if self.mode == Mode::Snapshot {
            let hi = text.trim_end_matches(ecma_space).len();
            text.truncate(hi);
            let trimmed = text.trim_start_matches(ecma_space).len();
            text.drain(..hi - trimmed);
        }
        Ok(text)
    }
}

// retain the original bounded event-slice API for the isolated core witness
pub fn render(events: &[Event<'_>], mode: Mode, limits: Limits) -> Result<String, Error> {
    // reject oversized input before any allocation to preserve admission order
    if events.len() > limits.events {
        return Err(Error::EventLimit);
    }
    let mut layout = Layout::new(mode, limits)?;
    // use the same streamed production path with borrowed witness events
    for &event in events {
        layout.accept(event)?;
    }
    layout.finish()
}

#[cfg(test)]
#[path = "html_nowrap_layout_tests.rs"]
mod tests;
