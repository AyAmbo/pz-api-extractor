#!/usr/bin/env python3
"""Generate Godot-style Sphinx RST documentation from PZ API snapshot JSON.

Produces class pages with:
  - Full inheritance chain + "Inherited By" list
  - Properties summary table (Type | Name | Default) linking to details
  - Methods summary table (Return | Signature) linking to details
  - Property Descriptions with anchors + separators
  - Method Descriptions with anchors + separators
  - Code examples where available

Usage:
    python docs-gen/generate_docs.py --snapshot output/pz-api-snapshot-b42.json --output docs-src/
"""

import json
import argparse
from pathlib import Path
from collections import defaultdict

PRIMITIVE_TYPES = {
    'boolean', 'number', 'string', 'integer', 'void', 'any', 'nil',
    'float', 'double', 'int', 'long', 'byte', 'short', 'char',
    'object', 'table', 'function', 'userdata',
}

# Java package → human-readable category
JAVA_CATEGORIES = {
    'zombie.characters': 'Characters',
    'zombie.iso': 'World & Objects',
    'zombie.scripting': 'Scripting',
    'zombie.entity': 'Entities',
    'zombie.vehicles': 'Vehicles',
    'zombie.audio': 'Audio',
    'zombie.ai': 'AI',
    'zombie.network': 'Networking',
    'zombie.ui': 'UI',
    'zombie.inventory': 'Inventory',
    'zombie.core': 'Core',
    'zombie.randomizedWorld': 'World Generation',
    'zombie.worldMap': 'World Map',
    'zombie.radio': 'Radio',
    'zombie.debug': 'Debug',
    'zombie.gameStates': 'Game States',
    'zombie.pathfind': 'Pathfinding',
    'zombie.globalObjects': 'Global Objects',
    'zombie.erosion': 'Erosion',
    'zombie.chat': 'Chat',
    'zombie.SandboxOptions': 'Sandbox Options',
    'zombie.combat': 'Combat',
    'zombie.config': 'Configuration',
    'zombie.Lua': 'Lua Bridge',
    'zombie.tileDepth': 'Tile Rendering',
    'zombie.seating': 'Seating',
    'zombie.basements': 'Basements',
    'zombie.popman': 'Population Manager',
    'zombie.text': 'Text & Fonts',
    'zombie.input': 'Input',
}


def safe_filename(name):
    return name.replace('/', '_').replace('\\', '_').replace(':', '_')


def type_ref(type_name, java_set, lua_set):
    """Convert type name to RST cross-reference."""
    if not type_name or type_name == 'void':
        return '``void``'
    base = type_name.rstrip('[]')
    suffix = '[]' if type_name.endswith('[]') else ''
    if '<' in base or '>' in base:
        return f'``{type_name}``'
    if base.lower() in {t.lower() for t in PRIMITIVE_TYPES}:
        return f'``{type_name}``'
    if base in java_set:
        return f':ref:`{base + suffix} <java-{base}>`'
    elif base in lua_set:
        return f':ref:`{base + suffix} <lua-{base}>`'
    return f'``{type_name}``'


def heading(text, char='='):
    return f'{text}\n{char * len(text)}'


# ---------------------------------------------------------------------------
# Data preparation
# ---------------------------------------------------------------------------

def build_inheritance(java_classes, lua_classes):
    """Build parent chains and children maps."""
    chains = {}       # name -> [parent, grandparent, ...]
    children = defaultdict(list)  # name -> [child1, child2, ...]

    for classes in [java_classes, lua_classes]:
        for name, cls in classes.items():
            parent = cls.get('parent')
            if parent:
                children[parent].append(name)
                chain = []
                current = parent
                visited = set()
                while current and current not in visited:
                    visited.add(current)
                    chain.append(current)
                    pcls = java_classes.get(current) or lua_classes.get(current)
                    current = pcls.get('parent') if pcls else None
                chains[name] = chain

    return chains, dict(children)


def categorize_java(java_classes):
    """Group Java classes by package."""
    cats = defaultdict(list)
    for name, cls in java_classes.items():
        qn = cls.get('qualified_name', '')
        assigned = False
        for prefix, cat in JAVA_CATEGORIES.items():
            if qn.startswith(prefix):
                cats[cat].append(name)
                assigned = True
                break
        if not assigned:
            if qn.startswith(('java.', 'javax.', 'jdk.')):
                cats['Java Standard Library'].append(name)
            elif qn.startswith(('org.', 'com.', 'gnu.', 'se.', 'pl.')):
                cats['Third-Party Libraries'].append(name)
            elif qn.startswith('fmod.'):
                cats['Audio (FMOD)'].append(name)
            else:
                cats['Other'].append(name)
    # Sort each category
    for cat in cats:
        cats[cat].sort(key=str.lower)
    return dict(sorted(cats.items(), key=lambda x: -len(x[1])))


def categorize_lua(lua_classes):
    """Group Lua classes by prefix."""
    cats = defaultdict(list)
    for name in lua_classes:
        if name.startswith('IS'):
            cats['UI Components'].append(name)
        elif name.startswith('umbrella.'):
            cats['Type Definitions'].append(name)
        elif name.startswith(('Debug', 'debug')):
            cats['Debug Tools'].append(name)
        elif name.startswith(('Server', 'Client')):
            cats['Networking'].append(name)
        elif name.startswith(('Recipe', 'Craft')):
            cats['Crafting'].append(name)
        else:
            cats['Other'].append(name)
    for cat in cats:
        cats[cat].sort(key=str.lower)
    return dict(sorted(cats.items(), key=lambda x: -len(x[1])))


def load_examples(path):
    """Load code examples JSON if it exists."""
    if path and Path(path).exists():
        with open(path) as f:
            return json.load(f)
    return {}


def load_doc_overrides(overrides_dir):
    """Load all doc override JSON files from the overrides directory.

    Returns a dict: class_name -> {description, notes, tutorials, properties, methods, examples}
    """
    overrides = {}
    if not overrides_dir or not Path(overrides_dir).exists():
        return overrides

    # Load auto-generated first (lower priority)
    auto_file = Path(overrides_dir) / 'auto_generated.json'
    if auto_file.exists():
        try:
            with open(auto_file) as f:
                data = json.load(f)
            if isinstance(data, dict):
                for class_name, doc_data in data.items():
                    if isinstance(doc_data, dict):
                        overrides[class_name] = doc_data
        except (json.JSONDecodeError, IOError):
            pass

    # Load agent-written batches second (higher priority, overwrites auto)
    for json_file in sorted(Path(overrides_dir).glob('batch_*.json')):
        try:
            with open(json_file) as f:
                data = json.load(f)
            if isinstance(data, dict):
                for class_name, doc_data in data.items():
                    if isinstance(doc_data, dict):
                        overrides[class_name] = doc_data
        except (json.JSONDecodeError, IOError) as e:
            print(f'  Warning: failed to load {json_file}: {e}')

    return overrides


# ---------------------------------------------------------------------------
# Class page generator (Godot-style)
# ---------------------------------------------------------------------------

def generate_class_page(name, cls, kind, output, java_set, lua_set,
                        chains, children_map, examples, doc_overrides=None):
    """Generate a Godot-style class reference page."""
    prefix = 'java' if kind == 'java' else 'lua'
    subdir = prefix
    override = (doc_overrides or {}).get(name, {})
    L = []  # output lines

    # ── Anchor + Title ──
    L.append(f'.. _{prefix}-{name}:')
    L.append('')
    L.append(heading(name))
    L.append('')

    # ── Inheritance chain ──
    chain = chains.get(name, [])
    if chain:
        refs = ' **<** '.join(type_ref(p, java_set, lua_set) for p in chain)
        L.append(f'**Inherits:** {refs}')
        L.append('')

    # ── Inherited By ──
    kids = sorted(children_map.get(name, []), key=str.lower)
    if kids:
        kid_refs = ', '.join(type_ref(k, java_set, lua_set) for k in kids[:40])
        extra = f', *... and {len(kids) - 40} more*' if len(kids) > 40 else ''
        L.append(f'**Inherited By:** {kid_refs}{extra}')
        L.append('')

    # ── Description ──
    L.append('.. rst-class:: classref-introduction-group')
    L.append('')
    L.append(heading('Description', '-'))
    L.append('')

    # Override description (Godot-quality, written by agents)
    if override.get('description'):
        L.append(override['description'])
        L.append('')

    if kind == 'java':
        if cls.get('qualified_name'):
            L.append(f'**Package:** ``{cls["qualified_name"]}``')
            L.append('')
        if cls.get('interfaces'):
            ifaces = ', '.join(type_ref(i, java_set, lua_set) for i in cls['interfaces'])
            L.append(f'**Implements:** {ifaces}')
            L.append('')
    else:
        if cls.get('source_file'):
            L.append(f'**Source:** ``{cls["source_file"]}``')
            L.append('')
        if cls.get('type_field'):
            L.append(f'**Type:** ``{cls["type_field"]}``')
            L.append('')

    # Notes and warnings from override
    for note in override.get('notes', []):
        if note.startswith('Warning:'):
            L.append(f'.. warning:: {note[8:].strip()}')
        else:
            L.append(f'.. note:: {note.replace("Note: ", "").strip()}')
        L.append('')

    # Tutorials / See also from override
    if override.get('tutorials'):
        L.append('**See also:**')
        L.append('')
        for tut in override['tutorials']:
            L.append(f'- {tut}')
        L.append('')

    # Code example (override examples take priority)
    override_examples = override.get('examples', {})
    if override_examples:
        for ex_name, ex_code in override_examples.items():
            L.append(f'**{ex_name.replace("_", " ").title()}:**')
            L.append('')
            L.append('.. code-block:: lua')
            L.append('')
            for eline in ex_code.split('\n'):
                L.append(f'   {eline}')
            L.append('')
    else:
        ex = examples.get(name)
        if ex:
            L.append('.. code-block:: lua')
            L.append('')
            for eline in ex.split('\n'):
                L.append(f'   {eline}')
            L.append('')

    # ── Properties Summary Table ──
    fields = cls.get('fields', [])
    if fields:
        L.append('.. rst-class:: classref-reftable-group')
        L.append('')
        L.append(heading('Properties', '-'))
        L.append('')
        L.append('.. list-table::')
        L.append('   :header-rows: 1')
        L.append('   :widths: 25 40 35')
        L.append('')
        L.append('   * - Type')
        L.append('     - Name')
        L.append('     - Default')
        for f in fields:
            ft = type_ref(f.get('field_type', 'any'), java_set, lua_set)
            safe_fn = f['name'].replace(' ', '_')
            name_ref = f':ref:`{f["name"]} <{prefix}-{name}-prop-{safe_fn}>`'
            L.append(f'   * - {ft}')
            L.append(f'     - {name_ref}')
            L.append(f'     -')
        L.append('')

    # ── Methods Summary Table ──
    methods = cls.get('methods', [])
    method_groups = {}
    for m in methods:
        method_groups.setdefault(m['name'], []).append(m)

    if methods:
        L.append('.. rst-class:: classref-reftable-group')
        L.append('')
        L.append(heading('Methods', '-'))
        L.append('')
        L.append('.. list-table::')
        L.append('   :header-rows: 1')
        L.append('   :widths: 20 80')
        L.append('')
        L.append('   * - Return')
        L.append('     - Method')

        for mname in sorted(method_groups.keys(), key=str.lower):
            for idx, m in enumerate(method_groups[mname]):
                ret = ', '.join(m.get('returns', [])) or 'void'
                ret_r = type_ref(ret, java_set, lua_set)

                # Build param preview
                parts = []
                for p in m.get('params', []):
                    pt = type_ref(p['param_type'], java_set, lua_set)
                    parts.append(f'{p["name"]}: {pt}')
                params = ', '.join(parts)

                anchor = f'{prefix}-{name}-method-{mname}'
                if idx > 0:
                    anchor += f'-{idx}'

                sig = f':ref:`{mname} <{anchor}>` ({params})'

                annotations = [a.lower() for a in m.get('annotations', [])]
                badges = ''
                if 'static' in annotations:
                    badges += ' **[static]**'
                if 'deprecated' in annotations:
                    badges += ' **[deprecated]**'

                L.append(f'   * - {ret_r}')
                L.append(f'     - {sig}{badges}')

        L.append('')

    # ── Property Descriptions ──
    if fields:
        L.append('.. rst-class:: classref-descriptions-group')
        L.append('')
        L.append(heading('Property Descriptions', '-'))
        L.append('')

        for fi, f in enumerate(fields):
            ft = type_ref(f.get('field_type', 'any'), java_set, lua_set)
            safe_fn = f['name'].replace(' ', '_')

            L.append(f'.. _{prefix}-{name}-prop-{safe_fn}:')
            L.append('')
            L.append('.. rst-class:: classref-property')
            L.append('')
            L.append(f'{ft} **{f["name"]}**')
            L.append('')

            # Use override description if available, otherwise snapshot description
            override_props = override.get('properties', {})
            desc = override_props.get(f['name']) or f.get('description')
            if desc:
                L.append(desc)
                L.append('')

            if fi < len(fields) - 1:
                L.append('.. rst-class:: classref-item-separator')
                L.append('')
                L.append('----')
                L.append('')

    # ── Method Descriptions ──
    if methods:
        L.append('')
        L.append('.. rst-class:: classref-descriptions-group')
        L.append('')
        L.append(heading('Method Descriptions', '-'))
        L.append('')

        sorted_groups = sorted(method_groups.items(), key=lambda x: x[0].lower())
        all_entries = []
        for mname, overloads in sorted_groups:
            for idx, m in enumerate(overloads):
                all_entries.append((mname, idx, m))

        for ei, (mname, idx, m) in enumerate(all_entries):
            ret = ', '.join(m.get('returns', [])) or 'void'
            ret_r = type_ref(ret, java_set, lua_set)

            anchor = f'{prefix}-{name}-method-{mname}'
            if idx > 0:
                anchor += f'-{idx}'

            # Build full signature
            parts = []
            for p in m.get('params', []):
                pt = type_ref(p['param_type'], java_set, lua_set)
                parts.append(f'{p["name"]}\\: {pt}')
            params = '\\ , '.join(parts)

            L.append(f'.. _{anchor}:')
            L.append('')
            L.append('.. rst-class:: classref-method')
            L.append('')

            sig = f'{ret_r} **{mname}** ({params})'
            annotations = [a.lower() for a in m.get('annotations', [])]
            if 'static' in annotations:
                sig += ' **[static]**'
            L.append(sig)
            L.append('')

            if 'deprecated' in annotations:
                L.append('.. deprecated::')
                L.append('')

            # Use override description if available
            override_methods = override.get('methods', {})
            desc = override_methods.get(mname) or m.get('description')
            if desc:
                L.append(desc)
                L.append('')

            if ei < len(all_entries) - 1:
                L.append('.. rst-class:: classref-item-separator')
                L.append('')
                L.append('----')
                L.append('')

    filepath = output / subdir / f'{safe_filename(name)}.rst'
    filepath.write_text('\n'.join(L))


# ---------------------------------------------------------------------------
# Index pages with categories + quick-jump
# ---------------------------------------------------------------------------

def generate_main_index(snapshot, output, version):
    stats = snapshot['stats']
    content = f"""{heading('Project Zomboid API Reference')}

Welcome to the complete API reference for **Project Zomboid {version}** (Build {snapshot.get('svn_revision', '?')}).

This reference documents **{stats['java_class_count']:,}** Java classes, **{stats['lua_class_count']:,}** Lua classes,
**{stats['event_count']}** events, and **{stats['global_function_count']}** global functions.

.. toctree::
   :maxdepth: 1
   :caption: Java Classes

   java/index

.. toctree::
   :maxdepth: 1
   :caption: Lua Classes

   lua/index

.. toctree::
   :maxdepth: 1
   :caption: Reference

   events/index
   globals/index
   changelog/b41-to-b42
"""
    (output / 'index.rst').write_text(content)


def generate_categorized_index(classes_dict, categories, kind, output, java_set, lua_set):
    """Generate an index page with categories + alphabetical quick-jump."""
    prefix = 'java' if kind == 'java' else 'lua'
    all_names = sorted(classes_dict.keys(), key=str.lower)
    L = []

    title = 'Java Classes' if kind == 'java' else 'Lua Classes'
    L.append(heading(title))
    L.append('')
    L.append(f'**{len(all_names):,}** {title.lower()}.')
    L.append('')

    # Quick-jump bar
    letters = sorted(set(n[0].upper() for n in all_names if n[0].isalpha()))
    jump_bar = ' | '.join(f':ref:`{lt} <{prefix}-idx-{lt}>`' for lt in letters)
    L.append(f'**Quick jump:** {jump_bar}')
    L.append('')
    L.append('----')
    L.append('')

    # By Category
    L.append(heading('By Category', '-'))
    L.append('')

    for cat_name, cat_classes in categories.items():
        L.append(heading(f'{cat_name} ({len(cat_classes)})', '~'))
        L.append('')
        L.append('.. hlist::')
        L.append('   :columns: 3')
        L.append('')
        for cn in cat_classes:
            L.append(f'   * :ref:`{cn} <{prefix}-{cn}>`')
        L.append('')

    L.append('----')
    L.append('')

    # Alphabetical listing
    L.append(heading('All Classes', '-'))
    L.append('')

    # Group by first letter
    by_letter = defaultdict(list)
    for n in all_names:
        letter = n[0].upper() if n[0].isalpha() else '#'
        by_letter[letter].append(n)

    for letter in sorted(by_letter.keys()):
        L.append(f'.. _{prefix}-idx-{letter}:')
        L.append('')
        L.append(heading(letter, '~'))
        L.append('')
        L.append('.. hlist::')
        L.append('   :columns: 3')
        L.append('')
        for cn in by_letter[letter]:
            L.append(f'   * :ref:`{cn} <{prefix}-{cn}>`')
        L.append('')

    # Hidden toctree for Sphinx to know about all pages
    L.append('.. toctree::')
    L.append('   :hidden:')
    L.append('   :maxdepth: 1')
    L.append('')
    for n in all_names:
        L.append(f'   {safe_filename(n)}')
    L.append('')

    (output / prefix / 'index.rst').write_text('\n'.join(L))


# ---------------------------------------------------------------------------
# Events page (Godot-style)
# ---------------------------------------------------------------------------

def generate_events_page(events, output, java_set, lua_set, event_examples):
    sorted_events = sorted(events, key=lambda e: e['name'])
    L = []
    L.append(heading('Events'))
    L.append('')
    L.append(f'Project Zomboid fires **{len(events)}** events that mods can hook into.')
    L.append('')

    client = sum(1 for e in events if 'Client' in e.get('context', []))
    server = sum(1 for e in events if 'Server' in e.get('context', []))
    mp = sum(1 for e in events if 'Multiplayer' in e.get('context', []))
    L.append(f'* **{client}** Client events')
    L.append(f'* **{server}** Server events')
    L.append(f'* **{mp}** Multiplayer events')
    L.append('')

    # Quick-jump
    letters = sorted(set(e['name'][0].upper() for e in events))
    jump = ' | '.join(f':ref:`{lt} <event-idx-{lt}>`' for lt in letters)
    L.append(f'**Quick jump:** {jump}')
    L.append('')
    L.append('----')
    L.append('')

    # Summary table
    L.append('.. rst-class:: classref-reftable-group')
    L.append('')
    L.append(heading('Event List', '-'))
    L.append('')
    L.append('.. list-table::')
    L.append('   :header-rows: 1')
    L.append('   :widths: 30 20 50')
    L.append('')
    L.append('   * - Event')
    L.append('     - Context')
    L.append('     - Description')
    for ev in sorted_events:
        ctx = ', '.join(ev.get('context', []))
        desc = (ev.get('description') or '')[:80]
        if len(ev.get('description') or '') > 80:
            desc += '...'
        L.append(f'   * - :ref:`{ev["name"]} <event-{ev["name"]}>`')
        L.append(f'     - {ctx}')
        L.append(f'     - {desc}')
    L.append('')
    L.append('----')
    L.append('')

    # Detailed descriptions
    L.append('.. rst-class:: classref-descriptions-group')
    L.append('')
    L.append(heading('Event Descriptions', '-'))
    L.append('')

    current_letter = ''
    for ei, event in enumerate(sorted_events):
        first_letter = event['name'][0].upper()
        if first_letter != current_letter:
            current_letter = first_letter
            L.append(f'.. _event-idx-{current_letter}:')
            L.append('')

        L.append(f'.. _event-{event["name"]}:')
        L.append('')
        L.append('.. rst-class:: classref-method')
        L.append('')

        params_str = ', '.join(
            f'{p["name"]}\\: {type_ref(p["param_type"], java_set, lua_set)}'
            for p in event.get('params', [])
        )
        L.append(f'**{event["name"]}** ({params_str})')
        L.append('')

        ctx = event.get('context', [])
        if ctx:
            L.append(f'*Context:* {" | ".join(f"**{c}**" for c in ctx)}')
            L.append('')

        if event.get('deprecated'):
            L.append('.. deprecated::')
            L.append('')

        desc = event.get('description')
        if desc:
            L.append(desc)
            L.append('')

        for p in event.get('params', []):
            pt = type_ref(p['param_type'], java_set, lua_set)
            L.append(f'- ``{p["name"]}`` — {pt}')
        if event.get('params'):
            L.append('')

        # Code example
        ex = event_examples.get(event['name'])
        if ex:
            L.append('**Example:**')
            L.append('')
            L.append('.. code-block:: lua')
            L.append('')
            for eline in ex.split('\n'):
                L.append(f'   {eline}')
            L.append('')
        else:
            params_list = ', '.join(p['name'] for p in event.get('params', []))
            L.append('.. code-block:: lua')
            L.append('')
            L.append(f'   local function on{event["name"]}({params_list})')
            L.append(f'       -- Handle {event["name"]}')
            L.append('   end')
            L.append(f'   Events.{event["name"]}.Add(on{event["name"]})')
            L.append('')

        if ei < len(sorted_events) - 1:
            L.append('.. rst-class:: classref-item-separator')
            L.append('')
            L.append('----')
            L.append('')

    (output / 'events' / 'index.rst').write_text('\n'.join(L))


# ---------------------------------------------------------------------------
# Global functions page
# ---------------------------------------------------------------------------

def generate_globals_page(global_funcs, output, java_set, lua_set):
    sorted_funcs = sorted(global_funcs, key=lambda f: f['name'].lower())
    L = []
    L.append(heading('Global Functions'))
    L.append('')
    L.append(f'**{len(global_funcs)}** global Lua functions.')
    L.append('')

    # Summary table
    L.append('.. rst-class:: classref-reftable-group')
    L.append('')
    L.append('.. list-table::')
    L.append('   :header-rows: 1')
    L.append('   :widths: 20 80')
    L.append('')
    L.append('   * - Return')
    L.append('     - Function')
    for func in sorted_funcs:
        ret = ', '.join(func.get('returns', [])) or 'void'
        ret_r = type_ref(ret, java_set, lua_set)
        parts = []
        for p in func.get('params', []):
            pt = type_ref(p['param_type'], java_set, lua_set)
            parts.append(f'{p["name"]}: {pt}')
        params = ', '.join(parts)
        L.append(f'   * - {ret_r}')
        L.append(f'     - :ref:`{func["name"]} <global-{func["name"]}>` ({params})')
    L.append('')
    L.append('----')
    L.append('')

    # Detailed descriptions
    L.append('.. rst-class:: classref-descriptions-group')
    L.append('')
    L.append(heading('Function Descriptions', '-'))
    L.append('')

    for fi, func in enumerate(sorted_funcs):
        L.append(f'.. _global-{func["name"]}:')
        L.append('')
        L.append('.. rst-class:: classref-method')
        L.append('')

        ret = ', '.join(func.get('returns', [])) or 'void'
        ret_r = type_ref(ret, java_set, lua_set)
        parts = []
        for p in func.get('params', []):
            pt = type_ref(p['param_type'], java_set, lua_set)
            parts.append(f'{p["name"]}\\: {pt}')
        params = '\\ , '.join(parts)
        L.append(f'{ret_r} **{func["name"]}** ({params})')
        L.append('')

        desc = func.get('description')
        if desc:
            L.append(desc)
            L.append('')

        if func.get('source'):
            L.append(f'**Source:** ``{func["source"]}``')
            L.append('')

        if fi < len(sorted_funcs) - 1:
            L.append('.. rst-class:: classref-item-separator')
            L.append('')
            L.append('----')
            L.append('')

    (output / 'globals' / 'index.rst').write_text('\n'.join(L))


# ---------------------------------------------------------------------------
# Changelog
# ---------------------------------------------------------------------------

def generate_changelog(diff_data, output, java_set, lua_set):
    s = diff_data['summary']
    L = []
    L.append(heading(f'API Changes: {diff_data["from_version"]} \u2192 {diff_data["to_version"]}'))
    L.append('')
    L.append(heading('Summary', '-'))
    L.append('')
    L.append(f'* **{s["classes_added"]:,}** classes added, **{s["classes_removed"]}** removed, **{s["classes_changed"]:,}** changed')
    L.append(f'* **{s["methods_added"]:,}** methods added, **{s["methods_removed"]:,}** removed')
    L.append(f'* **{s["events_added"]}** events added, **{s["events_removed"]}** removed, **{s["events_changed"]}** changed')
    L.append('')

    removed = diff_data['classes']['removed']
    if removed:
        L.append(heading('Removed Classes', '-'))
        L.append('')
        for cls in sorted(removed, key=lambda c: c['name']):
            rm = cls.get('removed_methods', [])
            L.append(f'* ``{cls["name"]}``' + (f' \u2014 {len(rm)} methods' if rm else ''))
        L.append('')

    removed_ev = diff_data['events']['removed']
    if removed_ev:
        L.append(heading('Removed Events', '-'))
        L.append('')
        for ev in sorted(removed_ev, key=lambda e: e['name']):
            L.append(f'* ``{ev["name"]}``')
        L.append('')

    changed_breaking = [c for c in diff_data['classes']['changed'] if c.get('removed_methods')]
    if changed_breaking:
        L.append(heading('Classes with Removed Methods', '-'))
        L.append('')
        for cls in sorted(changed_breaking, key=lambda c: c['name']):
            rm = cls['removed_methods']
            preview = ', '.join(f'``{m}``' for m in rm[:8])
            extra = f' ... +{len(rm) - 8}' if len(rm) > 8 else ''
            L.append(f'* ``{cls["name"]}`` \u2014 {preview}{extra}')
        L.append('')

    added = diff_data['classes']['added']
    java_added = [c for c in added if c.get('kind') == 'java']
    lua_added = [c for c in added if c.get('kind') == 'lua']

    if java_added:
        L.append(heading(f'New Java Classes ({len(java_added)})', '-'))
        L.append('')
        L.append('.. hlist::')
        L.append('   :columns: 3')
        L.append('')
        for cls in sorted(java_added, key=lambda c: c['name'])[:200]:
            am = cls.get('added_methods', [])
            L.append(f'   * ``{cls["name"]}``' + (f' ({len(am)})' if am else ''))
        if len(java_added) > 200:
            L.append(f'   * *... and {len(java_added) - 200} more*')
        L.append('')

    if lua_added:
        L.append(heading(f'New Lua Classes ({len(lua_added)})', '-'))
        L.append('')
        L.append('.. hlist::')
        L.append('   :columns: 3')
        L.append('')
        for cls in sorted(lua_added, key=lambda c: c['name'])[:200]:
            am = cls.get('added_methods', [])
            L.append(f'   * ``{cls["name"]}``' + (f' ({len(am)})' if am else ''))
        if len(lua_added) > 200:
            L.append(f'   * *... and {len(lua_added) - 200} more*')
        L.append('')

    added_ev = diff_data['events']['added']
    if added_ev:
        L.append(heading('New Events', '-'))
        L.append('')
        for ev in sorted(added_ev, key=lambda e: e['name']):
            change = ev.get('change', '')
            L.append(f'* ``{ev["name"]}``' + (f' \u2014 {change}' if change else ''))
        L.append('')

    changed_ev = diff_data['events']['changed']
    if changed_ev:
        L.append(heading('Changed Events', '-'))
        L.append('')
        for ev in sorted(changed_ev, key=lambda e: e['name']):
            L.append(f'* ``{ev["name"]}`` \u2014 {ev.get("change", "")}')
        L.append('')

    (output / 'changelog' / 'b41-to-b42.rst').write_text('\n'.join(L))


# ---------------------------------------------------------------------------
# Main
# ---------------------------------------------------------------------------

def main():
    parser = argparse.ArgumentParser(description='Generate Godot-style PZ API docs')
    parser.add_argument('--snapshot', required=True)
    parser.add_argument('--output', required=True)
    parser.add_argument('--diff', help='Diff report JSON for changelog')
    parser.add_argument('--version', default='B42.15.2')
    parser.add_argument('--event-examples', help='Event examples JSON')
    parser.add_argument('--java-examples', help='Java class examples JSON')
    parser.add_argument('--lua-examples', help='Lua class examples JSON')
    parser.add_argument('--overrides-dir', help='Directory with doc override JSON files')
    args = parser.parse_args()

    print(f'Loading snapshot: {args.snapshot}')
    with open(args.snapshot) as f:
        snapshot = json.load(f)

    output = Path(args.output)
    java_set = set(snapshot['java_classes'].keys())
    lua_set = set(snapshot['lua_classes'].keys())

    stats = snapshot['stats']
    print(f'  {len(java_set):,} Java, {len(lua_set):,} Lua, {stats["event_count"]} events')

    # Load optional examples
    event_examples = load_examples(args.event_examples)
    java_examples = load_examples(args.java_examples)
    lua_examples = load_examples(args.lua_examples)
    print(f'  Examples: {len(event_examples)} events, {len(java_examples)} Java, {len(lua_examples)} Lua')

    # Load doc overrides (Godot-quality docs written by agents)
    doc_overrides = load_doc_overrides(args.overrides_dir or 'docs-gen/overrides')
    print(f'  Doc overrides: {len(doc_overrides)} classes with enhanced documentation')

    # Build inheritance data
    print('  Building inheritance tree...')
    chains, children_map = build_inheritance(snapshot['java_classes'], snapshot['lua_classes'])
    print(f'  {len(chains)} classes with parents, {len(children_map)} classes with children')

    # Build categories
    java_cats = categorize_java(snapshot['java_classes'])
    lua_cats = categorize_lua(snapshot['lua_classes'])

    # Create directories
    for d in ['java', 'lua', 'events', 'globals', 'changelog']:
        (output / d).mkdir(parents=True, exist_ok=True)

    # 1. Index pages
    generate_main_index(snapshot, output, args.version)
    generate_categorized_index(snapshot['java_classes'], java_cats, 'java', output, java_set, lua_set)
    generate_categorized_index(snapshot['lua_classes'], lua_cats, 'lua', output, java_set, lua_set)
    print('  Index pages generated')

    # 2. Java class pages
    for name, cls in snapshot['java_classes'].items():
        generate_class_page(name, cls, 'java', output, java_set, lua_set,
                           chains, children_map, java_examples, doc_overrides)
    print(f'  {len(java_set):,} Java pages generated')

    # 3. Lua class pages
    for name, cls in snapshot['lua_classes'].items():
        generate_class_page(name, cls, 'lua', output, java_set, lua_set,
                           chains, children_map, lua_examples, doc_overrides)
    print(f'  {len(lua_set):,} Lua pages generated')

    # 4. Events + globals
    generate_events_page(snapshot['events'], output, java_set, lua_set, event_examples)
    generate_globals_page(snapshot['global_functions'], output, java_set, lua_set)
    print('  Events and globals generated')

    # 5. Changelog
    if args.diff:
        with open(args.diff) as f:
            diff_data = json.load(f)
        generate_changelog(diff_data, output, java_set, lua_set)
        print('  Changelog generated')

    print(f'\nDone! {len(java_set) + len(lua_set) + 5:,} RST files')


if __name__ == '__main__':
    main()
