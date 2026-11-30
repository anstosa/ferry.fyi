//! canonical ECMAScript own string-key enumeration order

/// apply array-index sorting before ordinary first-insertion order
pub(super) fn javascript_object_key_order(keys: &[String]) -> Vec<String> {
    let mut indexes = Vec::new();
    let mut ordinary = Vec::new();
    // array-index keys sort numerically while other strings retain insertion order
    for key in keys {
        match javascript_array_index(key) {
            Some(index) => indexes.push((index, key.clone())),
            None => ordinary.push(key.clone()),
        }
    }
    indexes.sort_by_key(|(index, _)| *index);
    indexes
        .into_iter()
        .map(|(_, key)| key)
        .chain(ordinary)
        .collect()
}

/// parse canonical ECMAScript array indexes while excluding 2^32 minus one
fn javascript_array_index(key: &str) -> Option<u32> {
    let index = key.parse::<u32>().ok()?;
    // only canonical decimal spellings below the reserved maximum are array indexes
    if index == u32::MAX || index.to_string() != key {
        return None;
    }
    Some(index)
}
