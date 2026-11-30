//! Dynamic llms.txt output controlled by the current public leaderboard state.

use super::static_policy_documents::decode_node_utf8;

const MARKER: &[u8] = b"<!-- LEADERBOARDS:";
const START: &[u8] = b"<!-- LEADERBOARDS:START -->";
const END: &[u8] = b"<!-- LEADERBOARDS:END -->";

/// The selected document is a deployment input, never an HTTP path parameter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LlmsLocation<'a> {
    DistributionLlms,
    ConfiguredOverride(&'a str),
}

/// Refresh the two public settings on each request.
pub trait StaticLlmsEffects {
    type Error;

    /// Read the configured file without exposing any path chosen by the client.
    fn read_llms(&mut self, location: LlmsLocation<'_>) -> Result<Vec<u8>, Self::Error>;

    /// Read the full current public content service, then project its indexing flag.
    fn read_leaderboard_indexing(
        &mut self,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send;

    /// Read only the existing public leaderboard feature gate.
    fn read_leaderboard_feature(
        &mut self,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send;
}

/// Perform file and live policy reads in the original order.
pub(super) async fn prepare_llms<F: StaticLlmsEffects>(
    override_path: Option<&str>,
    effects: &mut F,
) -> Result<Vec<u8>, F::Error> {
    let location = override_path.map_or(
        LlmsLocation::DistributionLlms,
        LlmsLocation::ConfiguredOverride,
    );
    let mut bytes = decode_node_utf8(effects.read_llms(location)?);
    let indexing = effects.read_leaderboard_indexing().await?;
    // the feature read still occurs when persisted indexing is already off
    let feature = effects.read_leaderboard_feature().await?;
    filter_leaderboard_llms(&mut bytes, feature && indexing);
    Ok(bytes)
}

/// Strip exact ASCII marker bytes from an already UTF-8-decoded representation.
pub fn filter_leaderboard_llms(bytes: &mut Vec<u8>, enabled: bool) {
    if enabled {
        remove_markers(bytes);
    } else {
        remove_first_section(bytes);
    }
}

/// Remove all exact markers with one in-place compaction pass.
fn remove_markers(bytes: &mut Vec<u8>) {
    let mut search = 0;
    let mut read = 0;
    let mut written = 0;
    // scan one shared prefix so repeated one-sided markers do not rescan the suffix
    while let Some(start) = find(bytes, search, MARKER) {
        search = start + MARKER.len();
        let length = if bytes[start..].starts_with(START) {
            START.len()
        } else if bytes[start..].starts_with(END) {
            END.len()
        } else {
            continue;
        };
        let end = skip_optional_lf(bytes, start + length);
        bytes.copy_within(read..start, written);
        written += start - read;
        read = end;
        search = end;
    }
    if read != 0 {
        let retained = written + bytes.len() - read;
        bytes.copy_within(read.., written);
        bytes.truncate(retained);
    }
}

/// Remove just the first non-greedy balanced start/end pair.
fn remove_first_section(bytes: &mut Vec<u8>) {
    let Some(first) = find(bytes, 0, START) else {
        return;
    };
    let Some(last) = find(bytes, first + START.len(), END) else {
        return;
    };
    let end = skip_optional_lf(bytes, last + END.len());
    let retained = bytes.len() - (end - first);
    bytes.copy_within(end.., first);
    bytes.truncate(retained);
}

/// Consume at most one literal LF and leave CRLF unchanged, as in the TS regex.
fn skip_optional_lf(bytes: &[u8], index: usize) -> usize {
    index + usize::from(bytes.get(index) == Some(&b'\n'))
}

/// Find an ASCII marker without examining unrelated UTF-8 code units.
fn find(bytes: &[u8], from: usize, marker: &[u8]) -> Option<usize> {
    let mut cursor = from;
    while let Some(offset) = bytes[cursor..].iter().position(|byte| *byte == marker[0]) {
        let at = cursor + offset;
        if bytes[at..].starts_with(marker) {
            return Some(at);
        }
        cursor = at + 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Port exact optional LF and first-balanced-section behavior.
    #[test]
    fn only_the_declared_markers_affect_the_document() {
        let body = b"a<!-- LEADERBOARDS:START -->\r\nsecret<!-- LEADERBOARDS:END -->\n\nb<!-- LEADERBOARDS:START -->rest";
        let mut hidden = body.to_vec();
        filter_leaderboard_llms(&mut hidden, false);
        assert_eq!(hidden, b"a\nb<!-- LEADERBOARDS:START -->rest");
        let mut visible = body.to_vec();
        filter_leaderboard_llms(&mut visible, true);
        assert_eq!(visible, b"a\r\nsecret\nbrest");
    }
}
