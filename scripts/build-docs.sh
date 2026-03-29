#!/bin/bash
# Generate API docs website from PZ API snapshot
# Usage: ./scripts/build-docs.sh [snapshot.json] [version]

set -e

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(dirname "$SCRIPT_DIR")"
SNAPSHOT="${1:-$ROOT/output/pz-api-snapshot-b42.json}"
DIFF="${ROOT}/output/diff-b41-b42.json"
VERSION="${2:-B42.15.2}"
OUTPUT="$ROOT/docs-src"
SITE="$ROOT/docs-site"

echo "=== PZ API Documentation Builder ==="
echo "Snapshot: $SNAPSHOT"
echo "Version: $VERSION"
echo ""

# Step 1: Generate RST from snapshot
echo "Step 1: Generating RST files..."
python3 "$ROOT/docs-gen/generate_docs.py" \
  --snapshot "$SNAPSHOT" \
  --output "$OUTPUT" \
  --diff "$DIFF" \
  --version "$VERSION"

# Step 2: Install Sphinx if needed
echo ""
echo "Step 2: Installing Sphinx..."
pip install -q -r "$OUTPUT/requirements.txt" 2>/dev/null || pip3 install -q -r "$OUTPUT/requirements.txt"

# Step 3: Build HTML
echo ""
echo "Step 3: Building HTML with Sphinx..."
sphinx-build -b html -j auto "$OUTPUT" "$SITE"

# Step 4: Strip cache-busting query strings from HTML
# Sphinx adds ?v=<hash> to CSS/JS links which breaks Tauri's asset protocol
echo ""
echo "Step 4: Stripping cache-busting query strings..."
find "$SITE" -name '*.html' -exec sed -i 's/\?v=[a-f0-9]*//g' {} +

echo ""
echo "=== Done! ==="
echo "Open: $SITE/index.html"
echo "Files: $(find "$SITE" -name '*.html' | wc -l) HTML pages"
