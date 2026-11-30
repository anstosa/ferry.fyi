//! Standalone entry point for the fixed-selector witness.

#[path = "html_fixed_selectors_impl.rs"]
mod queries;
#[path = "html_tree_storage.rs"]
pub mod storage;
pub use queries::{
    Selector, closest_row, first_match, has_html_class, text_content, visit_matches,
};

#[cfg(test)]
#[path = "html_fixed_selectors_tests.rs"]
mod tests;
