#!/usr/bin/env bash
set -euo pipefail

# run the canonical contract projection through the exact local TypeScript loader
readonly ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
cd "$ROOT"
exec /home/ubuntu/n/bin/node \
  scripts/register-esbuild.js \
  rust/src/ssr/generate_snapshot_schema_projection.cjs \
  --check
