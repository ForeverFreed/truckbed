#!/usr/bin/env bash
# Regenerate every committed, generated file from its source of truth:
#   openapi.json                         <- nitrate-api routes (utoipa)
#   settings.schema.json                 <- settings registry
#   packages/api-client-ts/src/schema.d.ts <- openapi.json
# Runs inside the dev container (dev/nitrate codegen). CI runs it and fails on any diff.
set -euo pipefail
cd "$(dirname "$0")/../.."

cargo run --quiet -p nitrate-server -- openapi > openapi.json
cargo run --quiet -p nitrate-server -- settings-schema > settings.schema.json
pnpm install --frozen-lockfile --silent
pnpm --filter @nitrate/api-client gen
echo "codegen: ok"
