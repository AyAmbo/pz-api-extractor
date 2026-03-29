# PZ API Extractor

Rust CLI tool that extracts, documents, and diffs Project Zomboid's Lua/Java API surface. Generates Sphinx documentation and migration rules used by [Modzboid](https://github.com/AyAmbo/modzboid).

## What it does

- Parses [Umbrella](https://github.com/asledgehammer/PZ-Rosetta-Umbrella) EmmyLua stubs (2,094 Java classes, 1,836 Lua classes)
- Scans PZ game Lua files (1,368 classes, 182 globals, 394 event hooks)
- Parses Java bytecode from `projectzomboid.jar` (2,906 PZ classes, 34,118 methods)
- Diffs two API snapshots to detect added/removed/changed classes, methods, events
- Generates Sphinx RST documentation (4,100+ pages)
- Produces migration rules JSON for the compatibility scanner

## Output

- **3,677 Java classes**, 34,118 methods documented
- **2,007 Lua classes**, 16,069 methods documented
- **234 events** with parameters and descriptions
- **5 version transition** migration rule sets (B41.78.16 through B42.15.0)

## Usage

```bash
cargo build --release

# Extract API snapshot from game files
./target/release/pz-api-extractor snapshot \
  --umbrella ./refs/umbrella \
  --game-lua /path/to/ProjectZomboid/media/lua \
  --java-jar /path/to/ProjectZomboid/projectzomboid.jar \
  --output ./output/pz-api-snapshot.json

# Diff two snapshots
./target/release/pz-api-extractor diff \
  --old ./output/pz-api-snapshot-b41.json \
  --new ./output/pz-api-snapshot-b42.json \
  --output ./output/diff-report.json

# Generate Sphinx docs
./target/release/pz-api-extractor sphinx \
  --snapshot ./output/pz-api-snapshot-b42.json \
  --output ./docs-src

# Build HTML docs
cd docs-src && pip install -r requirements.txt && sphinx-build -b html . ../docs-site
```

## Project Structure

```
src/                    # Rust source
docs-gen/               # Python doc generation helpers + override JSONs
docs-src/               # Sphinx config, templates, CSS
migration-extension/    # B41→B42 migration rules (used by Modzboid)
scripts/                # Build and packaging shell scripts
```

## Built With

This project was built with the help of [Claude Code](https://claude.ai/code) by Anthropic.

## License

[AGPL-3.0](LICENSE)

## Notice

This tool processes data from Project Zomboid by The Indie Stone. Project Zomboid is a trademark of The Indie Stone Ltd. This project is not affiliated with or endorsed by The Indie Stone.
