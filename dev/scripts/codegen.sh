#!/usr/bin/env bash
# Regenerate every committed, generated file from its source of truth:
#   openapi.json                         <- truckbed-api routes (utoipa)
#   settings.schema.json                 <- settings registry
#   packages/api-client-ts/src/schema.d.ts <- openapi.json
# Runs on the host (dev/scripts/check.sh quick) and in the dev container (dev/truckbed codegen).
# The check runs it and fails on any diff.
set -euo pipefail
cd "$(dirname "$0")/../.."

cargo run --quiet -p truckbed-server -- openapi > openapi.json
cargo run --quiet -p truckbed-server -- settings-schema > settings.schema.json
pnpm install --frozen-lockfile --silent
pnpm --filter @truckbed/api-client gen
echo "codegen: ok"
