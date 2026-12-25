#!/usr/bin/env bash
# Regenerate every committed, generated file from its source of truth:
#   openapi.json                         <- truckbed-api routes (utoipa)
#   settings.schema.json                 <- settings registry
#   packages/api-client-ts/src/schema.d.ts <- openapi.json
#   dev/scripts/codegen.sh [--no-install]    --no-install: the npm packages are installed already
# Runs on the host and in the dev container (dev/truckbed codegen). The check runs it and fails on
# any diff.
set -euo pipefail
cd "$(dirname "$0")/../.."

case "$#:${1:-}" in
    0: | 1:--no-install) ;;
    *) echo "usage: codegen.sh [--no-install]" >&2; exit 2 ;;
esac

cargo run --quiet -p truckbed-server -- openapi > openapi.json
cargo run --quiet -p truckbed-server -- settings-schema > settings.schema.json
[ "${1:-}" = --no-install ] || pnpm install --frozen-lockfile --silent
pnpm --filter @truckbed/api-client gen
echo "codegen: ok"
