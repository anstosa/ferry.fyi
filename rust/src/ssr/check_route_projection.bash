#!/usr/bin/env bash
set -euo pipefail

# run the canonical generator through the repository's exact TypeScript loader
readonly ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
cd "$ROOT"
exec /home/ubuntu/n/bin/node \
  scripts/register-esbuild.js \
  rust/src/ssr/generate_route_projection.cjs \
  --check
