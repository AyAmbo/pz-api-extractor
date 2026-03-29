#!/usr/bin/env python3
"""Extract all script property names from PZ game script files."""

import json
import re
import argparse
from pathlib import Path
from collections import defaultdict

BLOCK_TYPES = {
    'item', 'recipe', 'vehicle', 'model', 'sound', 'fixing',
    'evolvedrecipe', 'uniquerecipe', 'multistagebuild', 'mannequin',
    'animation', 'animationsmesh', 'entity', 'template', 'craftrecipe',
    'fluid', 'tag', 'clothingitem',
}


def parse_script_files(scripts_dir: Path) -> dict:
    properties = defaultdict(set)
    block_counts = defaultdict(int)

    for txt_file in scripts_dir.rglob('*.txt'):
        try:
            content = txt_file.read_text(errors='ignore')
        except:
            continue

        current_block_type = None
        brace_depth = 0
        waiting_for_brace = False

        for line in content.splitlines():
            stripped = line.strip()
            if not stripped or stripped.startswith('//'):
                continue
            # Skip block comments
            if stripped.startswith('/*'):
                continue

            # Check for block type declaration (might not have { on same line)
            if not current_block_type or brace_depth <= 1:
                for bt in BLOCK_TYPES:
                    if re.match(rf'^{bt}\s+\S+', stripped, re.IGNORECASE):
                        current_block_type = bt.lower()
                        block_counts[current_block_type] += 1
                        waiting_for_brace = True
                        break

            # Count braces
            opens = stripped.count('{')
            closes = stripped.count('}')
            brace_depth += opens - closes

            if waiting_for_brace and opens > 0:
                waiting_for_brace = False

            # Extract properties when inside a block (depth >= 2: module { block { prop=val } })
            if current_block_type and brace_depth >= 2 and '=' in stripped:
                m = re.match(r'^([A-Za-z_][\w.]*)\s*=', stripped)
                if m:
                    properties[current_block_type].add(m.group(1))

            # Reset when we exit the block
            if brace_depth <= 1:
                if current_block_type and not waiting_for_brace:
                    current_block_type = None

    result = {bt: sorted(props) for bt, props in sorted(properties.items())}
    return result, dict(block_counts)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--scripts-dir', required=True)
    parser.add_argument('--output', required=True)
    args = parser.parse_args()

    scripts_dir = Path(args.scripts_dir)
    print(f"Parsing: {scripts_dir}")
    properties, counts = parse_script_files(scripts_dir)

    total = sum(len(v) for v in properties.values())
    print(f"Found {total} unique properties across {len(properties)} block types:")
    for bt in sorted(properties.keys()):
        print(f"  {bt}: {len(properties[bt])} props ({counts.get(bt, 0)} blocks)")

    with open(args.output, 'w') as f:
        json.dump(properties, f, indent=2)
    print(f"Saved: {args.output}")


if __name__ == '__main__':
    main()
