#!/usr/bin/bash
# verify the isolated generated contract and route slice in private memory
set -Eeuo pipefail
test "$#" -eq 0

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../../.." && pwd -P)"
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
node=/home/ubuntu/n/bin/node
temp="$(mktemp -d /dev/shm/ferry-rust-contracts.XXXXXXXX)"

# remove only bounded generated artifacts
trap 'rm -f -- "$temp/api-tests" "$temp/api-tests.rmeta" "$temp/address-tests" "$temp/address-tests.rmeta" "$temp/address-no-std.rs" "$temp/address-no-std.rlib" "$temp/ticket-tests" "$temp/ticket-tests.rmeta" "$temp/ticket-no-std.rs" "$temp/ticket-no-std.rlib" "$temp/no-std.rs" "$temp/no-std.rlib"; rmdir -- "$temp"' EXIT

clean=(
  /usr/bin/env -i
  LC_ALL=C
  NODE_DISABLE_COMPILE_CACHE=1
  PATH="$rust:/usr/bin:/bin"
  TMPDIR=/dev/shm
)

"${clean[@]}" "$node" "$repo/scripts/generate-rust-contracts.mjs" --check
"${clean[@]}" "$node" --test "$repo/rust/src/contract/generator.test.mjs"
"${clean[@]}" "$node" "$repo/rust/tools/generate-schedule-contract.mjs" --check
"${clean[@]}" "$node" --test "$repo/rust/tools/generate-schedule-contract.test.mjs"
"${clean[@]}" "$node" "$here/generate-address-suggestions-contract.mjs" --check
"${clean[@]}" "$node" --test "$here/generate-address-suggestions-contract.test.mjs"
"${clean[@]}" "$node" "$here/generate-sailing-recommendation-request.mjs" --check
"${clean[@]}" "$node" --test "$here/generate-sailing-recommendation-request.test.mjs"
"${clean[@]}" "$node" "$repo/rust/tools/generate-ticket-contract.mjs" --check
"${clean[@]}" "$node" --test "$repo/rust/tools/generate-ticket-contract.test.mjs"
"${clean[@]}" "$node" "$here/generate-ticket-contract.mjs" --check
"${clean[@]}" "$node" --test "$here/generate-ticket-contract.test.mjs"
"${clean[@]}" "$node" --check "$here/address-suggestions-node-oracle.cjs"
"${clean[@]}" "$node" --check "$here/camera-frames-node-oracle.cjs"
"${clean[@]}" "$node" --check "$here/camera-line-detection-node-oracle.cjs"
"${clean[@]}" "$node" --check "$here/public-features-node-oracle.cjs"
"${clean[@]}" "$node" --check "$here/sailing-recommendations-node-oracle.cjs"
"${clean[@]}" "$node" --check "$here/current-schedule-node-oracle.cjs"
"${clean[@]}" "$node" --check "$here/fare-quote-node-oracle.cjs"
"${clean[@]}" "$node" --check "$here/fares-node-oracle.cjs"
"${clean[@]}" "$node" --check "$here/leaderboards-node-oracle.cjs"
"${clean[@]}" "$node" --check "$here/terminals-node-oracle.cjs"
"${clean[@]}" "$node" --check "$here/tickets-node-oracle.cjs"
"${clean[@]}" "$node" --check "$here/vessels-node-oracle.cjs"
"${clean[@]}" /usr/bin/timeout 15s /usr/bin/setpriv --no-new-privs \
  "$node" "$here/address-suggestions-node-oracle.cjs"
"${clean[@]}" /usr/bin/timeout 15s /usr/bin/setpriv --no-new-privs \
  "$node" "$here/camera-frames-node-oracle.cjs"
"${clean[@]}" /usr/bin/timeout 15s /usr/bin/setpriv --no-new-privs \
  "$node" "$here/camera-line-detection-node-oracle.cjs"
"${clean[@]}" /usr/bin/timeout 15s /usr/bin/setpriv --no-new-privs \
  "$node" "$here/public-features-node-oracle.cjs"
"${clean[@]}" /usr/bin/timeout 15s /usr/bin/setpriv --no-new-privs \
  "$node" "$here/sailing-recommendations-node-oracle.cjs"
"${clean[@]}" /usr/bin/timeout 15s /usr/bin/setpriv --no-new-privs \
  "$node" "$here/current-schedule-node-oracle.cjs"
"${clean[@]}" /usr/bin/timeout 15s /usr/bin/setpriv --no-new-privs \
  "$node" "$here/fare-quote-node-oracle.cjs"
"${clean[@]}" /usr/bin/timeout 15s /usr/bin/setpriv --no-new-privs \
  "$node" "$here/fares-node-oracle.cjs"
"${clean[@]}" /usr/bin/timeout 15s /usr/bin/setpriv --no-new-privs \
  "$node" "$here/leaderboards-node-oracle.cjs"
"${clean[@]}" /usr/bin/timeout 15s /usr/bin/setpriv --no-new-privs \
  "$node" "$here/terminals-node-oracle.cjs"
"${clean[@]}" /usr/bin/timeout 15s /usr/bin/setpriv --no-new-privs \
  "$node" "$here/tickets-node-oracle.cjs"
"${clean[@]}" /usr/bin/timeout 15s /usr/bin/setpriv --no-new-privs \
  "$node" "$here/vessels-node-oracle.cjs"
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check \
  "$repo/rust/src/contract/generated.rs" \
  "$repo/rust/src/contract/generated_schedule.rs" \
  "$repo/rust/src/contract/generated_tickets.rs" \
  "$repo/rust/src/contract/generated_tickets_tests.rs" \
  "$repo/rust/src/contract/mod.rs" \
  "$here/address_suggestions.rs" \
  "$here/address_suggestions_tests.rs" \
  "$here/camera_frames.rs" \
  "$here/camera_line_detection.rs" \
  "$here/current_schedule.rs" \
  "$here/fares.rs" \
  "$here/generated_address_suggestions.rs" \
  "$here/generated_sailing_recommendation_request.rs" \
  "$here/generated_ticket.rs" \
  "$here/leaderboards.rs" \
  "$here/mod.rs" \
  "$here/public_features.rs" \
  "$here/sailing_recommendations.rs" \
  "$here/sailing_recommendations_tests.rs" \
  "$here/terminals.rs" \
  "$here/tests.rs" \
  "$here/tickets.rs" \
  "$here/tickets_tests.rs" \
  "$here/vessels.rs"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings \
  --emit metadata "$here/tests.rs" -o "$temp/api-tests.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings \
  "$here/tests.rs" -o "$temp/api-tests"
"${clean[@]}" /usr/bin/timeout 10s /usr/bin/setpriv --no-new-privs \
  /usr/bin/unshare --user --map-current-user --net --pid --fork "$temp/api-tests"

"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings \
  --emit metadata "$here/address_suggestions_tests.rs" -o "$temp/address-tests.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings \
  "$here/address_suggestions_tests.rs" -o "$temp/address-tests"
"${clean[@]}" /usr/bin/timeout 10s /usr/bin/setpriv --no-new-privs \
  /usr/bin/unshare --user --map-current-user --net --pid --fork "$temp/address-tests"

# compile the isolated address boundary without the standard library
cat >"$temp/address-no-std.rs" <<EOF
#![no_std]
#![forbid(unsafe_code)]
pub mod contract {
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct WsfStatus {
        pub core_ready: Option<bool>,
        pub offline: bool,
        pub warming: Option<bool>,
    }
}
#[path = "$here/address_suggestions.rs"]
pub mod address_suggestions;
EOF
"${clean[@]}" "$rust/rustc" --edition 2024 --crate-name ferry_address_no_std \
  --crate-type lib -D warnings "$temp/address-no-std.rs" -o "$temp/address-no-std.rlib"

"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings \
  --emit metadata "$here/tickets_tests.rs" -o "$temp/ticket-tests.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings \
  "$here/tickets_tests.rs" -o "$temp/ticket-tests"
"${clean[@]}" /usr/bin/timeout 10s /usr/bin/setpriv --no-new-privs \
  /usr/bin/unshare --user --map-current-user --net --pid --fork "$temp/ticket-tests"

# compile the isolated ticket boundary without the standard library
cat >"$temp/ticket-no-std.rs" <<EOF
#![no_std]
#![forbid(unsafe_code)]
#[path = "$repo/rust/src/contract/generated_tickets.rs"]
pub mod generated_tickets;
pub mod contract {
    pub use crate::generated_tickets;
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct WsfStatus {
        pub core_ready: Option<bool>,
        pub offline: bool,
        pub warming: Option<bool>,
    }
}
#[path = "$here/tickets.rs"]
pub mod tickets;
EOF
"${clean[@]}" "$rust/rustc" --edition 2024 --crate-name ferry_ticket_no_std \
  --crate-type lib -D warnings "$temp/ticket-no-std.rs" -o "$temp/ticket-no-std.rlib"

# compile the same modules without the standard library
cat >"$temp/no-std.rs" <<EOF
#![no_std]
#![forbid(unsafe_code)]
#[path = "$repo/rust/src/contract/mod.rs"]
mod core_contract;
#[path = "$repo/rust/src/contract/generated_tickets.rs"]
pub mod generated_tickets;
pub mod contract {
    pub use crate::core_contract::*;
    pub use crate::generated_tickets;
}
#[path = "$here/mod.rs"]
pub mod api;
EOF
"${clean[@]}" "$rust/rustc" --edition 2024 --crate-name ferry_api_no_std \
  --crate-type lib -D warnings "$temp/no-std.rs" -o "$temp/no-std.rlib"
