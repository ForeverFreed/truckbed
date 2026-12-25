#!/usr/bin/env bash
# Fails when a tracked text file uses a British spelling TruckBed has converted to US English.
#   dev/scripts/check-spelling.sh
# Runs on the host and in the dev container: only git and bash. Docs, comments, messages and
# strings are US English; the decision is in docs/decisions.md. Each hit prints the file, the
# line, the word and the spelling to write instead.
set -euo pipefail
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$REPO"

# One pair per line: the British form, then the US form to write. Whole words, any case.
# Forms that are also US words are left out on purpose: "analyses" (the noun), "cancelled"
# (GitHub Actions' `cancelled()`), "towards", "dialogue".
PAIRS='
analyse analyze
analysed analyzed
analysing analyzing
behaviour behavior
behaviours behaviors
catalogue catalog
catalogues catalogs
centre center
centred centered
centres centers
colour color
coloured colored
colouring coloring
colours colors
defence defense
favourite favorite
favourites favorites
finalise finalize
finalised finalized
finalises finalizes
grey gray
greyed grayed
greys grays
honour honor
honoured honored
honouring honoring
honours honors
initialise initialize
initialised initialized
labelled labeled
labelling labeling
learnt learned
licence license
licences licenses
neighbour neighbor
neighbours neighbors
normalise normalize
normalised normalized
normalises normalizes
optimisation optimization
optimise optimize
optimised optimized
organise organize
organised organized
parenthesised parenthesized
programme program
recognise recognize
recognised recognized
serialise serialize
serialised serialized
spelt spelled
travelled traveled
whilst while
cancelling canceling
flavour flavor
'

# Paths that keep their wording (git pathspecs, tried against tracked files only).
EXCLUDE=(
    # Applied database migrations: sqlx checksums them, so even a comment must not change.
    ':!crates/db/migrations'
    # Third-party and verbatim texts.
    ':!LICENSE*' ':!plugin-api/LICENSE-*' ':!apps/ui/public/licenses'
    ':!docs/IDEA.md' ':!plugin-api/testing/legacy'
    # Lockfiles; this script itself lists the British forms.
    ':!*.lock' ':!pnpm-lock.yaml' ':!dev/scripts/check-spelling.sh'
)

regex="$(awk 'NF { printf "%s%s", sep, $1; sep = "|" }' <<<"$PAIRS")"
declare -A US
while read -r british us; do
    [[ -n "$british" ]] && US[$british]="$us"
done <<<"$PAIRS"

# git grep ends with 1 when nothing matches, and with more when it can't search.
hits="$(git grep -InwiE "$regex" -- . "${EXCLUDE[@]}")" || [[ $? -eq 1 ]] \
    || { echo "spelling: git grep failed, so nothing was checked" >&2; exit 1; }

if [[ -z "$hits" ]]; then
    echo "spelling: no British spellings"
    exit 0
fi

while IFS= read -r hit; do
    [[ -z "$hit" ]] && continue
    where="${hit%%:*}"
    rest="${hit#*:}"
    line="${rest%%:*}"
    text="${rest#*:}"
    while read -r word; do
        key="$(tr 'A-Z' 'a-z' <<<"$word")"
        echo "$where:$line: write \"${US[$key]:-?}\" instead of \"$word\""
    done < <(grep -oiwE "$regex" <<<"$text")
done <<<"$hits"
echo "spelling: $(grep -c . <<<"$hits") line(s) use British spellings (the repository uses US English)" >&2
exit 1
