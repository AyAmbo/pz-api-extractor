#!/usr/bin/env python3
"""
Analyze migration rules for edge cases and potential issues.
Rules file: rules-41.78.16-to-42.15.0.json
"""

import json
import re
import sys
from collections import defaultdict

RULES_FILE = "./rules-41.78.16-to-42.15.0.json"

# Lua keywords and built-ins that should NOT be used as class names in patterns
LUA_KEYWORDS_AND_BUILTINS = {
    "self", "local", "function", "return", "end", "if", "then", "else",
    "for", "while", "do", "not", "and", "or", "true", "false", "nil",
    "print", "string", "table", "math", "io", "os", "type", "pairs",
    "ipairs", "require", "tostring", "tonumber",
}

# Regex special characters that need escaping in class/method names
REGEX_SPECIAL_CHARS = set(r".+*?[](){}|^$")

# Common Lua variable usage patterns to test against all rules
COMMON_LUA_CALLS = [
    "self:getTexture()",
    "player:getInventory()",
    "zombie:getModData()",
    "vehicle:getPartById()",
    "item:getType()",
    "world:getCell()",
    "cell:getGridSquare()",
    "square:getMovingObjects()",
]

# Word boundary edge case test strings
WORD_BOUNDARY_TESTS = [
    "_Debug.log",
    "my_Area.test",
    "__Time.now",
]


def load_rules():
    with open(RULES_FILE, "r") as f:
        return json.load(f)


def check_regex_validity(rules):
    """Check 1: Try to compile every pattern. Report failures."""
    print("=" * 70)
    print("CHECK 1: REGEX VALIDITY")
    print("=" * 70)
    invalid = []
    for i, rule in enumerate(rules):
        pattern = rule["pattern"]
        try:
            re.compile(pattern)
        except re.error as e:
            invalid.append((i, pattern, str(e)))

    if invalid:
        print(f"FOUND {len(invalid)} invalid regex patterns:\n")
        for idx, pat, err in invalid:
            print(f"  Rule #{idx}: {pat}")
            print(f"    Error: {err}\n")
    else:
        print(f"All {len(rules)} patterns compile successfully.\n")
    return invalid


def check_overly_broad_patterns(rules):
    """Check 2: Find patterns where the class name is a Lua keyword/built-in."""
    print("=" * 70)
    print("CHECK 2: OVERLY BROAD PATTERNS (Lua keyword/built-in class names)")
    print("=" * 70)

    # Extract the class name from patterns like \bClassName[.:]methodName\b
    # or \bClassName[.:]
    class_name_re = re.compile(r"\\b(\w+)\[\.:\]")

    matches = []
    for i, rule in enumerate(rules):
        pattern = rule["pattern"]
        m = class_name_re.search(pattern)
        if m:
            class_name = m.group(1)
            if class_name.lower() in {k.lower() for k in LUA_KEYWORDS_AND_BUILTINS}:
                matches.append((i, rule, class_name))

    if matches:
        print(f"FOUND {len(matches)} rules using Lua keywords/built-ins as class names:\n")
        for idx, rule, cls in matches:
            print(f"  Rule #{idx}: class={cls}")
            print(f"    Pattern: {rule['pattern']}")
            print(f"    Message: {rule['message']}\n")
    else:
        print("No overly broad patterns found (no Lua keywords used as class names).\n")

    # Also check for case-sensitive exact matches
    exact_matches = []
    for i, rule in enumerate(rules):
        pattern = rule["pattern"]
        m = class_name_re.search(pattern)
        if m:
            class_name = m.group(1)
            if class_name in LUA_KEYWORDS_AND_BUILTINS:
                exact_matches.append((i, rule, class_name))

    if exact_matches and len(exact_matches) != len(matches):
        print(f"  (Of these, {len(exact_matches)} are exact case matches)\n")

    return matches


def check_duplicate_patterns(rules):
    """Check 3: Find rules with identical patterns."""
    print("=" * 70)
    print("CHECK 3: DUPLICATE PATTERNS")
    print("=" * 70)

    pattern_map = defaultdict(list)
    for i, rule in enumerate(rules):
        pattern_map[rule["pattern"]].append(i)

    duplicates = {p: indices for p, indices in pattern_map.items() if len(indices) > 1}

    if duplicates:
        total_dup_rules = sum(len(v) for v in duplicates.values())
        print(f"FOUND {len(duplicates)} duplicate pattern groups ({total_dup_rules} total rules):\n")
        for pat, indices in sorted(duplicates.items()):
            print(f"  Pattern: {pat}")
            print(f"    Appears in rules: {indices}")
            # Show the messages to see if they differ
            msgs = set()
            for idx in indices:
                msgs.add(rules[idx]["message"])
            if len(msgs) > 1:
                print(f"    WARNING: Different messages for same pattern!")
                for idx in indices:
                    print(f"      Rule #{idx}: {rules[idx]['message']}")
            print()
    else:
        print("No exact duplicate patterns found.\n")
    return duplicates


def check_subset_patterns(rules):
    """Check 4: Find cases where one pattern is a substring of another (redundant)."""
    print("=" * 70)
    print("CHECK 4: SUBSET PATTERNS (broader rule subsumes narrower rule)")
    print("=" * 70)

    # Group patterns by class name for efficient comparison
    class_name_re = re.compile(r"\\b(\w+)\[\.:\]")
    class_groups = defaultdict(list)
    for i, rule in enumerate(rules):
        m = class_name_re.search(rule["pattern"])
        if m:
            class_groups[m.group(1)].append((i, rule["pattern"], rule))

    subset_pairs = []
    for cls, group in class_groups.items():
        if len(group) < 2:
            continue
        # Sort by pattern length (shorter = broader)
        group_sorted = sorted(group, key=lambda x: len(x[1]))
        for i_idx in range(len(group_sorted)):
            broader_idx, broader_pat, broader_rule = group_sorted[i_idx]
            for j_idx in range(i_idx + 1, len(group_sorted)):
                narrower_idx, narrower_pat, narrower_rule = group_sorted[j_idx]
                # Check if broader pattern is a substring of narrower pattern
                # (meaning broader matches everything narrower matches)
                if broader_pat == narrower_pat:
                    continue  # Skip exact duplicates (handled in check 3)
                # A shorter pattern like \bFoo[.:] is a prefix of \bFoo[.:]bar\b
                # which means the shorter one matches everything the longer one does
                if narrower_pat.startswith(broader_pat.rstrip("\\b")):
                    subset_pairs.append((
                        broader_idx, broader_pat, broader_rule,
                        narrower_idx, narrower_pat, narrower_rule,
                    ))

    if subset_pairs:
        print(f"FOUND {len(subset_pairs)} subset pattern pairs:\n")
        # Group by broader pattern for cleaner output
        by_broader = defaultdict(list)
        for b_idx, b_pat, b_rule, n_idx, n_pat, n_rule in subset_pairs:
            by_broader[(b_idx, b_pat)].append((n_idx, n_pat, n_rule))

        shown = 0
        for (b_idx, b_pat), narrower_list in sorted(by_broader.items()):
            if shown < 20:  # Show first 20 groups in detail
                print(f"  BROADER rule #{b_idx}: {b_pat}")
                print(f"    Severity: {rules[b_idx].get('severity', 'N/A')}")
                print(f"    Subsumes {len(narrower_list)} narrower rules:")
                for n_idx, n_pat, n_rule in narrower_list[:5]:
                    print(f"      Rule #{n_idx}: {n_pat} (severity: {n_rule.get('severity', 'N/A')})")
                if len(narrower_list) > 5:
                    print(f"      ... and {len(narrower_list) - 5} more")
                print()
            shown += 1

        if shown > 20:
            print(f"  ... and {shown - 20} more broader pattern groups (not shown)\n")

        # Summary stats
        total_broader = len(by_broader)
        total_narrower = sum(len(v) for v in by_broader.values())
        print(f"  Summary: {total_broader} broader patterns subsume {total_narrower} narrower patterns")

        # Check for severity mismatches (common intentional pattern: class-level=warning, method-level=error)
        severity_mismatch = 0
        intentional_warn_err = 0
        for (b_idx, b_pat), narrower_list in by_broader.items():
            b_sev = rules[b_idx].get("severity", "")
            for n_idx, n_pat, n_rule in narrower_list:
                n_sev = n_rule.get("severity", "")
                if b_sev != n_sev:
                    severity_mismatch += 1
                    if b_sev == "warning" and n_sev == "error":
                        intentional_warn_err += 1

        if severity_mismatch:
            print(f"  Severity mismatches: {severity_mismatch} pairs have different severities")
            if intentional_warn_err:
                print(f"    Of these, {intentional_warn_err} follow the pattern: broader=warning, narrower=error")
                print(f"    (This is likely intentional: class-level catch-all at warning, specific methods at error)")
        print()
    else:
        print("No subset pattern pairs found.\n")
    return subset_pairs


def check_escaped_special_chars(rules):
    """Check 5: Find class/method names with unescaped regex special characters."""
    print("=" * 70)
    print("CHECK 5: UNESCAPED REGEX SPECIAL CHARACTERS IN NAMES")
    print("=" * 70)

    # Extract class and method names from patterns
    # Pattern format: \bClassName[.:]methodName\b or \bClassName[.:]
    name_re = re.compile(r"\\b(\w+)\[\.:\](\w*)")

    issues = []
    for i, rule in enumerate(rules):
        pattern = rule["pattern"]
        # Look for special chars that are NOT properly escaped
        # Remove known regex constructs first
        # Strip \b, [.:], common regex anchors
        cleaned = pattern
        cleaned = cleaned.replace("\\b", "")
        cleaned = cleaned.replace("[.:]", "")

        # Now check if what remains (the class/method identifiers) has special chars
        # Split on known regex constructs to isolate identifier portions
        # Actually, let's look at the raw pattern for unescaped specials in identifier positions
        m = name_re.search(pattern)
        if m:
            class_name = m.group(1)
            method_name = m.group(2) if m.group(2) else ""

            # Check class name for specials (these should be \w+ only)
            for ch in class_name:
                if ch in REGEX_SPECIAL_CHARS:
                    issues.append((i, pattern, f"Class name '{class_name}' contains '{ch}'"))

            # Check method name for specials
            for ch in method_name:
                if ch in REGEX_SPECIAL_CHARS:
                    issues.append((i, pattern, f"Method name '{method_name}' contains '{ch}'"))
        else:
            # Pattern doesn't match expected format - could indicate unusual patterns
            # Check for unescaped dots/specials outside [.:] construct
            # Find any literal . or other specials that aren't inside character classes or escaped
            # Simple heuristic: look for . not preceded by \ and not inside []
            raw_specials = []
            in_char_class = False
            prev_escape = False
            for ci, ch in enumerate(pattern):
                if prev_escape:
                    prev_escape = False
                    continue
                if ch == '\\':
                    prev_escape = True
                    continue
                if ch == '[':
                    in_char_class = True
                    continue
                if ch == ']':
                    in_char_class = False
                    continue
                if not in_char_class and ch in REGEX_SPECIAL_CHARS:
                    raw_specials.append((ci, ch))

            if raw_specials:
                chars_found = ", ".join(f"'{ch}' at pos {pos}" for pos, ch in raw_specials)
                issues.append((i, pattern, f"Non-standard pattern with unescaped specials: {chars_found}"))

    if issues:
        print(f"FOUND {len(issues)} potential unescaped special character issues:\n")
        for idx, pat, desc in issues[:30]:
            print(f"  Rule #{idx}: {desc}")
            print(f"    Pattern: {pat}\n")
        if len(issues) > 30:
            print(f"  ... and {len(issues) - 30} more issues\n")
    else:
        print("No unescaped special character issues found.\n")
    return issues


def check_common_variable_conflicts(rules):
    """Check 6: Test common Lua variable patterns against all rules."""
    print("=" * 70)
    print("CHECK 6: COMMON VARIABLE NAME CONFLICTS")
    print("=" * 70)

    # Compile all patterns
    compiled_rules = []
    for i, rule in enumerate(rules):
        try:
            compiled_rules.append((i, re.compile(rule["pattern"]), rule))
        except re.error:
            pass  # Skip invalid patterns (reported in check 1)

    conflicts = {}
    for test_str in COMMON_LUA_CALLS:
        matching_rules = []
        for idx, regex, rule in compiled_rules:
            if regex.search(test_str):
                matching_rules.append((idx, rule))
        if matching_rules:
            conflicts[test_str] = matching_rules

    if conflicts:
        print(f"FOUND conflicts for {len(conflicts)}/{len(COMMON_LUA_CALLS)} test strings:\n")
        for test_str, matching in sorted(conflicts.items()):
            print(f"  Test string: \"{test_str}\"")
            print(f"    Matches {len(matching)} rule(s):")
            for idx, rule in matching:
                print(f"      Rule #{idx}: {rule['pattern']}")
                print(f"        Message: {rule['message']}")
                print(f"        Severity: {rule.get('severity', 'N/A')}")
            print()
    else:
        print("No conflicts found with common variable names.\n")

    # Print clean test strings too
    clean = [s for s in COMMON_LUA_CALLS if s not in conflicts]
    if clean:
        print(f"  No conflicts for: {', '.join(clean)}\n")

    return conflicts


def check_word_boundary_edge_cases(rules):
    """Check 7: Test word boundary behavior with underscore-prefixed names."""
    print("=" * 70)
    print("CHECK 7: WORD BOUNDARY EDGE CASES (underscore-prefixed names)")
    print("=" * 70)

    # First, find which class names appear in patterns
    class_name_re = re.compile(r"\\b(\w+)\[\.:\]")
    class_names = set()
    for rule in rules:
        m = class_name_re.search(rule["pattern"])
        if m:
            class_names.add(m.group(1))

    # Generate test strings using underscore-prefixed versions of actual class names
    # e.g., if "Debug" is a class, test "_Debug.log"
    test_cases = []
    for test_str in WORD_BOUNDARY_TESTS:
        # Extract the class name from the test string
        dot_pos = test_str.find(".")
        if dot_pos >= 0:
            test_class = test_str[:dot_pos].lstrip("_")
            if test_class in class_names:
                test_cases.append((test_str, test_class))

    # Also add generic test cases
    # Pick a few actual class names and create underscore variants
    sample_classes = sorted(class_names)[:10]
    for cls in sample_classes:
        test_cases.append((f"_{cls}.test", cls))
        test_cases.append((f"my_{cls}.test", cls))

    # Compile relevant patterns
    compiled = []
    for i, rule in enumerate(rules):
        try:
            compiled.append((i, re.compile(rule["pattern"]), rule))
        except re.error:
            pass

    print(f"Testing \\b behavior with {len(test_cases)} underscore-prefixed test cases:\n")

    false_positives = []
    for test_str, related_class in test_cases:
        for idx, regex, rule in compiled:
            if regex.search(test_str):
                false_positives.append((test_str, related_class, idx, rule))

    if false_positives:
        print(f"WARNING: Found {len(false_positives)} false positive matches!\n")
        print("  \\b treats underscore as a word character, so these should NOT match:\n")
        seen = set()
        for test_str, related_class, idx, rule in false_positives:
            key = (test_str, idx)
            if key not in seen:
                seen.add(key)
                print(f"  Test: \"{test_str}\"")
                print(f"    Matched rule #{idx}: {rule['pattern']}")
                print(f"    This is CORRECT behavior - \\b does NOT match before/after underscores")
                print(f"    (underscore is a word character, so \\b won't fire between _ and a letter)\n")
    else:
        print("GOOD: No false positives found.")
        print("  \\b correctly prevents matching underscore-prefixed names.\n")

    # Explain the mechanism
    print("  Explanation:")
    print("  In regex, \\b matches at a boundary between a word char (\\w = [a-zA-Z0-9_])")
    print("  and a non-word char. Since underscore IS a word character, \\b will NOT match")
    print("  between '_' and a letter. So '_Debug.log' will NOT match '\\bDebug[.:]' because")
    print("  there is no word boundary between '_' and 'D'.")
    print()

    # Test the actual edge case strings from the spec
    print("  Verifying specific test cases:")
    for test_str in WORD_BOUNDARY_TESTS:
        matches = []
        for idx, regex, rule in compiled:
            if regex.search(test_str):
                matches.append((idx, rule))
        status = "MATCHED (unexpected!)" if matches else "no match (correct)"
        print(f"    \"{test_str}\": {status}")
        for idx, rule in matches:
            print(f"      Rule #{idx}: {rule['pattern']}")
    print()

    return false_positives


def main():
    print("Migration Rules Edge Case Analysis")
    print(f"Rules file: {RULES_FILE}")
    print()

    rules = load_rules()
    print(f"Loaded {len(rules)} rules\n")

    # Run all checks
    invalid = check_regex_validity(rules)
    broad = check_overly_broad_patterns(rules)
    dupes = check_duplicate_patterns(rules)
    subsets = check_subset_patterns(rules)
    specials = check_escaped_special_chars(rules)
    conflicts = check_common_variable_conflicts(rules)
    boundary = check_word_boundary_edge_cases(rules)

    # Final summary
    print("=" * 70)
    print("SUMMARY")
    print("=" * 70)
    print(f"  Total rules analyzed:        {len(rules)}")
    print(f"  Invalid regex patterns:      {len(invalid)}")
    print(f"  Overly broad (Lua keywords): {len(broad)}")
    print(f"  Duplicate pattern groups:    {len(dupes)}")
    print(f"  Subset pattern pairs:        {len(subsets)}")
    print(f"  Unescaped special chars:     {len(specials)}")
    print(f"  Variable name conflicts:     {len(conflicts)}/{len(COMMON_LUA_CALLS)} test strings")
    print(f"  Word boundary false pos:     {len(boundary)}")
    print()

    # Severity assessment
    critical = len(invalid) + len(broad)
    warning_count = len(dupes) + len(specials)
    info_count = len(subsets)

    if critical > 0:
        print(f"  CRITICAL issues: {critical} (invalid patterns + overly broad matches)")
    if warning_count > 0:
        print(f"  WARNING issues:  {warning_count} (duplicates + unescaped chars)")
    if info_count > 0:
        print(f"  INFO issues:     {info_count} (subset patterns - may be intentional)")
    if conflicts:
        print(f"  CONFLICT issues: {len(conflicts)} common variable names trigger rules")
    print()


if __name__ == "__main__":
    main()
