#!/bin/bash
# Checks for new Umbrella releases we haven't processed yet.
# Run this on a schedule or before starting work to detect new PZ versions.
#
# Exit codes:
#   0 — already up to date
#   1 — new version available (or error)

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

UMBRELLA_DIR="$PROJECT_ROOT/../refs/umbrella"
OUTPUT_DIR="$PROJECT_ROOT/output"

if [ ! -d "$UMBRELLA_DIR/.git" ]; then
    echo "ERROR: Umbrella repo not found at $UMBRELLA_DIR"
    exit 1
fi

# Fetch latest tags from remote (suppress auth noise)
git -C "$UMBRELLA_DIR" fetch --tags 2>/dev/null

latest_remote="$(git -C "$UMBRELLA_DIR" tag --sort=-creatordate | head -1)"
latest_processed="$(ls "$OUTPUT_DIR"/pz-api-snapshot-*.json 2>/dev/null | sort | tail -1 | grep -oP '(?<=pz-api-snapshot-).*(?=\.json)' || true)"

echo "Latest Umbrella tag:  ${latest_remote:-<none>}"
echo "Latest processed:     ${latest_processed:-<none>}"

if [ -z "$latest_remote" ]; then
    echo "WARNING: No tags found in Umbrella repo"
    exit 1
fi

if [ "$latest_remote" != "$latest_processed" ]; then
    echo ""
    echo "NEW VERSION AVAILABLE — run: ./scripts/update-api.sh $latest_remote"
    exit 1
else
    echo ""
    echo "Already up to date."
    exit 0
fi
