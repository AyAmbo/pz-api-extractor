#!/bin/bash
# Package built docs as a Project Modzboid extension
set -e

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(dirname "$SCRIPT_DIR")"
SITE="$ROOT/docs-site"
EXT="$ROOT/docs-extension"

if [ ! -d "$SITE" ]; then
    echo "Error: docs-site/ not found. Run build-docs.sh first."
    exit 1
fi

echo "Packaging docs extension..."
mkdir -p "$EXT/docs"
cp -r "$SITE"/* "$EXT/docs/"

cat > "$EXT/extension.json" << 'EOF'
{
  "id": "pz-api-docs",
  "name": "PZ API Documentation — B42.15.2",
  "version": "42.15.2",
  "type": "docs",
  "author": "Project Modzboid",
  "description": "Complete PZ Lua/Java API reference. 40,287 methods, 234 events, fully searchable."
}
EOF

echo "Extension packaged: $EXT/"
echo "Files: $(find "$EXT" -type f | wc -l)"
