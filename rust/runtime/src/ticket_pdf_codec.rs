//! Validate the closed decoder protocol and project codes to saved wallet references.

use super::ticket_pdf::{Decoded, Failure, MAX_CODES, MAX_PAGES};

pub(super) const MAGIC: &[u8; 8] = b"FFYTKT1\n";
pub(super) const MEDIA: &str = "application/vnd.ferry.ticket-codes.v1";
const MAX_CODE: usize = 2048;
const BARCODE: u8 = 1;
const QR: u8 = 2;

/// Bound one complete reply for the requested code budget.
pub(super) const fn max_reply(max_codes: usize) -> usize {
    MAGIC.len() + 9 + max_codes * (3 + MAX_CODE)
}

/// Read one framed field without accepting truncation.
fn take<'a>(input: &mut &'a [u8], length: usize) -> Result<&'a [u8], Failure> {
    let value = input.get(..length).ok_or(Failure::Temporary)?;
    *input = &input[length..];
    Ok(value)
}

/// Match the browser scanner's saved reference so both paths share one wallet identity.
pub(super) fn saved_code(qr: bool, text: &str) -> String {
    // barcodes are stored as decoded text
    if !qr {
        return text.to_owned();
    }
    let mut saved = String::with_capacity(3 + text.len());
    saved.push_str("qr:");
    // percent-encode exactly what encodeURIComponent escapes
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            saved.push(char::from(byte));
        } else {
            saved.push_str(&format!("%{byte:02X}"));
        }
    }
    saved
}

/// Require a complete versioned reply before exposing any code to the wallet.
pub(super) fn decode(raw: &[u8], max_pages: usize, max_codes: usize) -> Result<Decoded, Failure> {
    let mut input = raw.strip_prefix(MAGIC).ok_or(Failure::Temporary)?;
    let header = take(&mut input, 9)?;
    let pages = u32::from_be_bytes(header[..4].try_into().map_err(|_| Failure::Temporary)?);
    let count = u32::from_be_bytes(header[4..8].try_into().map_err(|_| Failure::Temporary)?);
    let mut partial = match header[8] {
        0 => false,
        1 => true,
        _ => return Err(Failure::Temporary),
    };
    let pages = pages as usize;
    let count = count as usize;
    // an empty or excessive page set and an expanded code budget are never successful
    if pages == 0 || pages > max_pages.min(MAX_PAGES) || count > max_codes.min(MAX_CODES) {
        return Err(Failure::Temporary);
    }
    let mut codes = Vec::with_capacity(count);
    // validate every code in page order before any wallet transaction is possible
    for _ in 0..count {
        let head = take(&mut input, 3)?;
        let qr = match head[0] {
            BARCODE => false,
            QR => true,
            _ => return Err(Failure::Temporary),
        };
        let length = usize::from(u16::from_be_bytes([head[1], head[2]]));
        // the decoder never emits empty or oversized text
        if length == 0 || length > MAX_CODE {
            return Err(Failure::Temporary);
        }
        let text =
            std::str::from_utf8(take(&mut input, length)?).map_err(|_| Failure::Temporary)?;
        // the decoder already trimmed and dropped control characters
        if text.trim() != text || text.chars().any(char::is_control) {
            return Err(Failure::Temporary);
        }
        let saved = saved_code(qr, text);
        // a duplicate means the child did not apply its own contract
        if codes.contains(&saved) {
            return Err(Failure::Temporary);
        }
        // an escaped link can outgrow the wallet column and is reported as missing
        if saved.len() > MAX_CODE {
            partial = true;
            continue;
        }
        codes.push(saved);
    }
    // a second reply or trailing metadata cannot hide behind a valid frame
    if !input.is_empty() {
        return Err(Failure::Temporary);
    }
    Ok(Decoded {
        pages,
        codes,
        partial,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Encode one synthetic reply in the child's framing.
    fn reply(pages: u32, partial: u8, codes: &[(u8, &str)]) -> Vec<u8> {
        let mut wire = MAGIC.to_vec();
        wire.extend_from_slice(&pages.to_be_bytes());
        wire.extend_from_slice(&(codes.len() as u32).to_be_bytes());
        wire.push(partial);
        for (kind, text) in codes {
            wire.push(*kind);
            wire.extend_from_slice(&(text.len() as u16).to_be_bytes());
            wire.extend_from_slice(text.as_bytes());
        }
        wire
    }

    /// Saved references match the browser's encodeURIComponent form.
    #[test]
    fn saved_codes_match_the_browser() {
        assert_eq!(
            saved_code(false, "111000222333444555"),
            "111000222333444555"
        );
        assert_eq!(
            saved_code(true, "https://example.test/t?VisualID=42 ü(x)"),
            "qr:https%3A%2F%2Fexample.test%2Ft%3FVisualID%3D42%20%C3%BC(x)"
        );
    }

    /// Only a complete in-budget reply becomes a wallet import.
    #[test]
    fn complete_reply_is_required() {
        let valid = reply(
            2,
            0,
            &[(1, "111000222333444555"), (2, "https://example.test/t")],
        );
        let decoded = decode(&valid, 12, MAX_CODES).unwrap();
        assert_eq!(decoded.pages, 2);
        assert_eq!(
            decoded.codes,
            ["111000222333444555", "qr:https%3A%2F%2Fexample.test%2Ft"]
        );
        assert!(!decoded.partial);
        assert!(decode(&reply(1, 0, &[]), 1, 1).unwrap().codes.is_empty());
        let long = "/".repeat(700);
        let escaped = decode(&reply(1, 0, &[(2, &long)]), 1, 1).unwrap();
        assert!(escaped.codes.is_empty() && escaped.partial);
        let mut trailing = valid.clone();
        trailing.push(0);
        // truncation, expansion and invalid fields all fail closed
        for wire in [
            trailing,
            valid[..valid.len() - 1].to_vec(),
            reply(0, 0, &[]),
            reply(13, 0, &[]),
            reply(1, 2, &[]),
            reply(1, 0, &[(3, "123")]),
            reply(1, 0, &[(1, " 123")]),
            reply(1, 0, &[(1, "12\n3")]),
            reply(1, 0, &[(1, "")]),
            reply(1, 0, &[(1, "123"), (1, "123")]),
        ] {
            assert!(decode(&wire, 12, MAX_CODES).is_err());
        }
        assert!(decode(&valid, 1, MAX_CODES).is_err());
        assert!(decode(&valid, 12, 1).is_err());
        let mut invalid = reply(1, 0, &[(1, "12")]);
        let end = invalid.len() - 1;
        invalid[end] = 0xff;
        assert!(decode(&invalid, 12, MAX_CODES).is_err());
    }
}
