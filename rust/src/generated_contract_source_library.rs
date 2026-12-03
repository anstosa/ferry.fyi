//! Compile the canonical TypeScript-derived contracts together as a dependency-free source target.
//! The actual generated tables and types are preserved; runtime transport selection is external.

#![forbid(unsafe_code)]

#[path = "contract/source_graph.rs"]
pub mod contract;

// the pure compute owner uses the same generated contract definitions
pub mod jobs {
    pub mod alert_subscription_rules;
    pub mod observability;
}

#[cfg(test)]
#[path = "contract/source_graph_tests.rs"]
mod generated_contract_tests;
