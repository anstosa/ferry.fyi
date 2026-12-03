//! Exercise the same static-index redirect planner with inert Node fixture inputs.

#![forbid(unsafe_code)]

pub mod static_index_redirect;

use static_index_redirect::plan_index_redirect;
use std::{
    fmt::Write as _,
    io::{self, BufRead, BufWriter, Write},
};

/// Decode an inert Accept field without treating header whitespace as a delimiter.
fn accept_value(value: &str) -> Option<String> {
    if value == "-" {
        return None;
    }
    assert!(value.is_ascii() && value.len().is_multiple_of(2));
    let bytes = (0..value.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&value[at..at + 2], 16).unwrap())
        .collect();
    Some(String::from_utf8(bytes).unwrap())
}

/// Emit the full result with a separate marker for a bodyless response.
fn observe(line: &str) -> String {
    let mut fields = line.split('\t');
    let id = fields.next().unwrap();
    let method = fields.next().unwrap();
    let path = fields.next().unwrap();
    let accept = accept_value(fields.next().unwrap());
    assert!(fields.next().is_none());
    let Some(result) = plan_index_redirect(method, path, accept.as_deref()) else {
        return format!("{id}\tcontinue");
    };
    let mut body = String::new();
    if let Some(bytes) = result.body {
        // record exact bytes before any representation or socket adapter touches them
        for byte in bytes {
            write!(body, "{byte:02x}").unwrap();
        }
    } else {
        body.push('-');
    }
    format!(
        "{id}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{body}",
        result.status,
        result.location,
        result.cache_control,
        result.cdn_cache_control,
        result.surrogate_control,
        result.vary,
        result.content_type.unwrap_or("-"),
        result.content_length,
    )
}

/// Read only fixture inputs and emit the planner's own results.
fn main() -> io::Result<()> {
    let mut writer = BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        writeln!(writer, "{}", observe(&line?))?;
    }
    writer.flush()
}

/// HEAD has the same length as GET, while refusing to retain a body slice.
#[cfg(test)]
#[test]
fn head_keeps_negotiated_representation_length() {
    let get = plan_index_redirect("GET", "/index.html", Some("text/html")).unwrap();
    let head = plan_index_redirect("HEAD", "/INDEX.HTML/", Some("text/html")).unwrap();
    assert_eq!(head.content_length, get.body.unwrap().len());
    assert!(head.body.is_none());
    assert_eq!(head.content_type, get.content_type);
}

/// An unacceptable offer still redirects and never renders the index file.
#[cfg(test)]
#[test]
fn incompatible_accept_keeps_the_empty_redirect() {
    let result = plan_index_redirect("GET", "/index.html", Some("application/json")).unwrap();
    assert_eq!(result.status, 301);
    assert_eq!(result.content_length, 0);
    assert_eq!(result.content_type, None);
    assert_eq!(result.body, Some(&[][..]));
    assert!(plan_index_redirect("GET", "/index.html//", None).is_none());
}

/// Preserve the exact nested Accept parser rather than the hoisted older copy.
#[cfg(test)]
#[test]
fn installed_parser_keeps_first_values_and_constraints_after_quality() {
    for (header, expected) in [
        ("text/html;foo=blocked;FOO=*", None),
        ("text/html;q=0; q=1", None),
        ("text/html;q=.5;foo=blocked", None),
        ("text/html;q=; q=0", Some("text/html; charset=utf-8")),
        (
            "text/html;foo=*;FOO=blocked",
            Some("text/html; charset=utf-8"),
        ),
    ] {
        let result = plan_index_redirect("GET", "/index.html", Some(header)).unwrap();
        assert_eq!(result.content_type, expected);
    }
}
