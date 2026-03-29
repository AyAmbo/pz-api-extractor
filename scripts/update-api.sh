#!/bin/bash
# Usage: ./scripts/update-api.sh [version_tag]
# Example: ./scripts/update-api.sh 42.16.0
#
# This script:
# 1. Updates Umbrella stubs to the specified tag (or latest)
# 2. Generates a new API snapshot
# 3. Diffs against the previous snapshot
# 4. Generates deprecation rules and changelog
# 5. Copies rules to the app's data directory

set -euo pipefail

# ── Resolve project root (one level above scripts/) ──────────────────────────
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$PROJECT_ROOT"

UMBRELLA_DIR="$PROJECT_ROOT/../refs/umbrella"
OUTPUT_DIR="$PROJECT_ROOT/output"
EXTRACTOR="$PROJECT_ROOT/target/release/pz-api-extractor"
GAME_DIR="$PROJECT_ROOT/../pz-game"
TAURI_RESOURCES="$PROJECT_ROOT/../modzboid/src-tauri/resources"

# ── Ensure output directory exists ───────────────────────────────────────────
mkdir -p "$OUTPUT_DIR"

# ── 1. Update Umbrella stubs ──────────────────────────────────────────────────
if [ ! -d "$UMBRELLA_DIR/.git" ]; then
    echo "ERROR: Umbrella repo not found at $UMBRELLA_DIR"
    echo "       Expected a git repo at refs/umbrella relative to project root"
    exit 1
fi

echo "Fetching Umbrella tags..."
git -C "$UMBRELLA_DIR" fetch --tags 2>&1

# Determine version tag
if [ $# -ge 1 ] && [ -n "$1" ]; then
    VERSION_TAG="$1"
    echo "Checking out Umbrella tag: $VERSION_TAG"
    git -C "$UMBRELLA_DIR" checkout "$VERSION_TAG" 2>&1
else
    # Checkout the latest tag
    LATEST_TAG="$(git -C "$UMBRELLA_DIR" tag --sort=-creatordate | head -1)"
    if [ -z "$LATEST_TAG" ]; then
        echo "ERROR: No tags found in Umbrella repo"
        exit 1
    fi
    VERSION_TAG="$LATEST_TAG"
    echo "No version specified — using latest Umbrella tag: $VERSION_TAG"
    git -C "$UMBRELLA_DIR" checkout "$VERSION_TAG" 2>&1
fi

# ── 2. Ensure extractor binary is built ──────────────────────────────────────
if [ ! -f "$EXTRACTOR" ]; then
    echo "Extractor binary not found — building..."
    cargo build --release --manifest-path "$PROJECT_ROOT/Cargo.toml"
fi

# ── 3. Generate new API snapshot ─────────────────────────────────────────────
NEW_SNAPSHOT="$OUTPUT_DIR/pz-api-snapshot-${VERSION_TAG}.json"
echo ""
echo "=== Generating API snapshot for $VERSION_TAG ==="
"$EXTRACTOR" extract \
    --umbrella "$UMBRELLA_DIR/library" \
    --game "$GAME_DIR" \
    --output "$NEW_SNAPSHOT" \
    --version "$VERSION_TAG" \
    --fill-descriptions

echo "Snapshot written to: $NEW_SNAPSHOT"

# ── 4. Find previous snapshot ─────────────────────────────────────────────────
PREV_SNAPSHOT=""
# List all snapshots sorted by name, exclude the one we just created
while IFS= read -r f; do
    if [ "$f" != "$NEW_SNAPSHOT" ]; then
        PREV_SNAPSHOT="$f"
    fi
done < <(ls -1 "$OUTPUT_DIR"/pz-api-snapshot-*.json 2>/dev/null | sort)

# ── 5. Diff against previous snapshot ────────────────────────────────────────
if [ -n "$PREV_SNAPSHOT" ]; then
    PREV_VERSION="$(basename "$PREV_SNAPSHOT" .json | grep -oP '(?<=pz-api-snapshot-).*')"
    DIFF_JSON="$OUTPUT_DIR/diff-${PREV_VERSION}-to-${VERSION_TAG}.json"
    DEPRECATION_RULES="$OUTPUT_DIR/deprecation-rules.json"
    CHANGELOG_MD="$OUTPUT_DIR/changelog-${PREV_VERSION}-to-${VERSION_TAG}.md"

    echo ""
    echo "=== Diffing $PREV_VERSION -> $VERSION_TAG ==="
    "$EXTRACTOR" diff \
        --old "$PREV_SNAPSHOT" \
        --new "$NEW_SNAPSHOT" \
        --output "$DIFF_JSON" \
        --rules "$DEPRECATION_RULES" \
        --markdown "$CHANGELOG_MD"

    # ── 6. Print human-readable changelog ────────────────────────────────────
    echo ""
    echo "=== Changelog ==="
    "$EXTRACTOR" changelog --diff "$DIFF_JSON"

    # ── 7. Copy deprecation rules to Tauri resources ──────────────────────────
    if [ -f "$DEPRECATION_RULES" ]; then
        if [ -d "$TAURI_RESOURCES" ]; then
            cp "$DEPRECATION_RULES" "$TAURI_RESOURCES/deprecation-rules.json"
            echo ""
            echo "Deprecation rules copied to: $TAURI_RESOURCES/deprecation-rules.json"
        else
            echo ""
            echo "NOTE: Tauri resources dir not found at $TAURI_RESOURCES — skipping copy"
        fi
    fi
else
    echo ""
    echo "No previous snapshot found — skipping diff (this is the first snapshot)"
fi

echo ""
echo "Done. Files written to $OUTPUT_DIR/"
