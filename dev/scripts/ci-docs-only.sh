#!/usr/bin/env bash
# Prints true when every file a change touches is documentation or an issue form, and false
# otherwise. CI runs its full jobs on false and only its docs job on true.
#   dev/scripts/ci-docs-only.sh <before> <after>    a push: the two commits compared directly
#   dev/scripts/ci-docs-only.sh <base>...<head>     a pull request: what its branch changed
# A change that can't be compared (a new branch, or a forced push whose old commit is gone) or
# that touches no file prints false.
set -euo pipefail
cd "$(dirname "$0")/../.."

[ "$#" -gt 0 ] || { echo "usage: ci-docs-only.sh <before> <after> | <base>...<head>" >&2; exit 2; }
# Without rename detection a renamed file counts under both its names.
if ! files="$(git diff --name-only --no-renames "$@" --)"; then
    echo "can't compare $*: taking it as a change to more than docs" >&2
    echo false
    exit 0
fi
docs_only=false
if [ -n "$files" ]; then
    docs_only=true
    while IFS= read -r file; do
        case "$file" in
            *.md | docs/* | LICENSE | .github/ISSUE_TEMPLATE/*) ;;
            *) docs_only=false ;;
        esac
    done <<<"$files"
fi
echo "$docs_only"
