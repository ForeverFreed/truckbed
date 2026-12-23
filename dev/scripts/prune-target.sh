#!/usr/bin/env bash
# Deletes build output that no build has used for a while from the Cargo build folder.
#   dev/scripts/prune-target.sh [--dry-run] [days]    days defaults to 7, and is at least 2
# Runs on the host and in the dev container, on the folder each side builds into: target/ on the
# host, /state/target in the container (CARGO_TARGET_DIR). The check runs it as its last step.
#
# Cargo keeps one folder per unit it has ever built and never deletes one. A dependency update, a
# new toolchain or an edited profile gives the units it touches a new hash, and the old folders
# stay: without this the build folder only grows.
#
# "Used" comes from access times. Cargo reads a unit's fingerprint files whenever it checks that
# the unit is up to date, also when nothing is rebuilt, so a unit folder
# (<profile>/build/<package>/<hash>) in which no file was read for that long belongs to no build
# that still runs. The same goes for rustc's incremental folders (<profile>/incremental/<crate>-<hash>),
# which are read when their crate is compiled. Deleting one that is needed after all only costs
# its rebuild. Everything else in the build folder is left alone.
#
# Most filesystems are mounted relatime, which records a read at most once a day: hence the
# two-day minimum. On a noatime mount reads leave no trace, so nothing is deleted.
set -euo pipefail
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$REPO"

dry_run=
if [[ "${1:-}" == "--dry-run" ]]; then
    dry_run=1
    shift
fi
days="${1:-7}"
if [[ $# -gt 1 || ! "$days" =~ ^[0-9]+$ || "$days" -lt 2 ]]; then
    echo "usage: dev/scripts/prune-target.sh [--dry-run] [days]    (days: a whole number, 2 or more)" >&2
    exit 2
fi

target="${CARGO_TARGET_DIR:-target}"
if [[ ! -d "$target" ]]; then
    echo "nothing to prune: no build folder at $target"
    exit 0
fi
if command -v findmnt >/dev/null 2>&1 \
    && findmnt -no OPTIONS -T "$target" | tr ',' '\n' | grep -qx noatime; then
    echo "skipped: $target is on a noatime mount, which doesn't record when build output was last used"
    exit 0
fi

# Reads file paths, prints the unit or incremental folder each one is in (the outermost one).
folders() {
    awk -F/ '{
        path = $1
        for (i = 2; i < NF; i++) {
            path = path "/" $i
            if ($(i - 1) == "incremental" || (i > 2 && $(i - 2) == "build" && $i ~ /^[0-9a-f]+$/ && length($i) == 16)) {
                print path
                next
            }
        }
    }' | sort -u
}

stale="$(comm -23 \
    <(find "$target" -type f | folders) \
    <(find "$target" -type f -atime "-$days" | folders))"
if [[ -z "$stale" ]]; then
    echo "nothing in $target has gone unused for $days days"
    exit 0
fi

count=0
kb=0
while IFS= read -r dir; do
    count=$((count + 1))
    kb=$((kb + $(du -sk "$dir" | cut -f1)))
    if [[ -z "$dry_run" ]]; then
        rm -rf -- "$dir"
        # A package that is no longer built leaves its folder under build/ empty.
        parent="$(dirname "$dir")"
        if [[ "$(basename "$(dirname "$parent")")" == build ]]; then
            rmdir -- "$parent" 2>/dev/null || true
        fi
    fi
done <<<"$stale"

verb="deleted"
[[ -n "$dry_run" ]] && verb="would delete"
echo "$verb $count folders of build output unused for $days days in $target ($((kb / 1024)) MiB)"
