//! Mod auto-updater: compares B41/B42 API snapshots, scans mod Lua files for
//! deprecated APIs, and applies safe mechanical renames.
//!
//! # Design principles
//! - Conservative: only auto-fix unambiguous string renames.
//! - Backup-first: creates a whole-directory `.b41bak/` backup before touching anything.
//! - Clear reporting: every change is recorded with file + line.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use anyhow::{Context, Result};
use regex::Regex;
use serde::{Serialize, Deserialize};
use walkdir::WalkDir;

use crate::types::*;

// ─── Public data types ────────────────────────────────────────────────────────

/// Rename of a method within a class (or across classes when a method moved).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MethodRename {
    /// The class the method lived in under B41 (simple name, e.g. `IsoPlayer`).
    pub class_name: String,
    /// B41 method name.
    pub old_method: String,
    /// B42 method name.
    pub new_method: String,
}

/// A parameter-list change on a method (flagged for manual review).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParamChange {
    pub class_name: String,
    pub method_name: String,
    pub b41_param_count: usize,
    pub b42_param_count: usize,
}

/// An API that was removed with no known replacement.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemovedApi {
    pub kind: String,  // "class", "method", "event"
    pub name: String,  // fully qualified for methods: "ClassName:method"
}

/// Compiled migration information derived from comparing B41 and B42 snapshots.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct MigrationMap {
    /// Simple class renames and class-nestings, e.g. `Season` → `ErosionConfig.Season`.
    #[serde(default)]
    pub class_renames: Vec<(String, String)>,
    /// Method renames within a class, e.g. `IsoPlayer:getBodyDamage` → `getBodyPart`.
    #[serde(default)]
    pub method_renames: Vec<MethodRename>,
    /// Event renames, e.g. `WeaponSwing` → `OnWeaponSwing`.
    #[serde(default)]
    pub event_renames: Vec<(String, String)>,
    /// APIs that are simply gone with no replacement.
    #[serde(default)]
    pub removed_no_replacement: Vec<RemovedApi>,
    /// Methods whose parameter list changed (needs manual review).
    #[serde(default)]
    pub param_changes: Vec<ParamChange>,
    /// require() path renames that follow from class renames, e.g.
    /// `"zombie/iso/weather/AirFront"` → `"zombie/iso/weather/ClimateManager/AirFront"`.
    #[serde(default)]
    pub require_renames: Vec<(String, String)>,
    /// Hand-curated notes for specific APIs (keyed by API name).
    #[serde(default)]
    pub notes: HashMap<String, String>,
}

/// One deprecated-API usage found in a mod's Lua source.
#[derive(Debug, Clone)]
pub struct DeprecatedUsage {
    pub file: String,
    pub line: u32,
    /// The exact old API reference as written in source.
    pub old_api: String,
    /// Replacement string, if one is known.
    pub replacement: Option<String>,
    /// Whether the transformer can rewrite this automatically.
    pub auto_fixable: bool,
    /// Category: `"class_rename"`, `"method_rename"`, `"event_rename"`,
    /// `"class_removed"`, `"method_removed"`, `"event_removed"`, `"param_change"`.
    pub category: String,
}

/// One change that was actually written to a file.
#[derive(Debug, Clone)]
pub struct AppliedChange {
    pub file: String,
    pub line: u32,
    pub old_text: String,
    pub new_text: String,
    pub category: String,
}

/// Result of running the transformer over a mod directory.
#[derive(Debug, Default)]
pub struct MigrationResult {
    pub files_scanned: u32,
    pub files_modified: u32,
    pub changes_applied: Vec<AppliedChange>,
    /// Usages that need a human: removed APIs, param changes, ambiguous matches.
    pub manual_review: Vec<DeprecatedUsage>,
}

// ─── 1. Migration map generator ───────────────────────────────────────────────

/// Build a `MigrationMap` by comparing B41 and B42 snapshots.
///
/// Matching rules (conservative):
/// * **Class nesting**: B42 has `Outer.B41Name` → recorded as rename.
/// * **Class rename**: B41 class absent in B42, but a B42 class shares ≥ 80 % of
///   method names → recorded as rename.
/// * **Method rename**: inside the *same* class, old method removed and exactly
///   one new method added with the same parameter count.  We also require that
///   the new name is not a known existing B41 method (to avoid cross-class FP).
/// * **Event rename**: removed event name appears as a substring of exactly one
///   new event name (or vice-versa).
pub fn generate_migration_map(b41: &ApiSnapshot, b42: &ApiSnapshot) -> MigrationMap {
    let mut map = MigrationMap::default();

    // ── Class renames / nestings ─────────────────────────────────────────────

    let b42_java_names: HashSet<&str> = b42.java_classes.keys().map(|s| s.as_str()).collect();
    let b42_lua_names:  HashSet<&str> = b42.lua_classes.keys().map(|s| s.as_str()).collect();
    let b41_java_names: HashSet<&str> = b41.java_classes.keys().map(|s| s.as_str()).collect();
    let b41_lua_names:  HashSet<&str> = b41.lua_classes.keys().map(|s| s.as_str()).collect();

    // Build a map from simple-suffix → full B42 name (for nesting detection)
    // e.g.  "ClimateManager.AirFront"  →  last segment "AirFront"
    let b42_java_by_suffix: HashMap<&str, Vec<&str>> = build_suffix_map(&b42.java_classes);
    let b42_lua_by_suffix:  HashMap<&str, Vec<&str>> = build_suffix_map(&b42.lua_classes);

    // Collect all B42 method name sets (for rename-detection similarity check)
    let b42_java_methods: HashMap<&str, HashSet<&str>> = b42.java_classes.iter()
        .map(|(n, c)| (n.as_str(), c.methods.iter().map(|m| m.name.as_str()).collect()))
        .collect();
    let b42_lua_methods: HashMap<&str, HashSet<&str>> = b42.lua_classes.iter()
        .map(|(n, c)| (n.as_str(), c.methods.iter().map(|m| m.name.as_str()).collect()))
        .collect();

    // Common inherited methods that many classes share — exclude from rename matching
    let common_inherited: HashSet<&str> = [
        "new", "isValid", "update", "start", "stop", "perform", "waitToStart",
        "initialise", "close", "prerender", "render", "derive", "Type",
        "onMouseDown", "onMouseUp", "onMouseMove", "onMouseMoveOutside",
    ].iter().copied().collect();

    // ── Java class renames ───────────────────────────────────────────────────
    let mut class_rename_old: HashSet<String> = HashSet::new();

    for (name, b41_cls) in &b41.java_classes {
        if b42_java_names.contains(name.as_str()) {
            continue; // still exists
        }

        // 1. Nesting: does B42 have exactly one class ending in `.Name`?
        if let Some(candidates) = b42_java_by_suffix.get(name.as_str()) {
            if candidates.len() == 1 {
                map.class_renames.push((name.clone(), candidates[0].to_string()));
                class_rename_old.insert(name.clone());
                continue;
            }
        }

        // 2. Rename: look for a 80%+ UNIQUE method-overlap match in B42 classes.
        let b41_methods: HashSet<&str> = b41_cls.methods.iter()
            .map(|m| m.name.as_str())
            .filter(|n| !common_inherited.contains(n))
            .collect();
        if b41_methods.is_empty() || b41_methods.len() < 3 {
            // Too few unique methods to reliably match
            // Can't match on 0 methods – mark removed
            map.removed_no_replacement.push(RemovedApi {
                kind: "class".to_string(),
                name: name.clone(),
            });
            continue;
        }

        let mut best_score = 0.0f64;
        let mut best_b42: Option<&str> = None;

        for (b42_name, b42_methods_set) in &b42_java_methods {
            if b41_java_names.contains(b42_name) {
                continue; // existed in B41, not a rename candidate
            }
            let overlap = b41_methods.intersection(b42_methods_set).count() as f64;
            let score = overlap / b41_methods.len() as f64;
            if score > best_score {
                best_score = score;
                best_b42 = Some(b42_name);
            }
        }

        if best_score >= 0.80 {
            if let Some(new_name) = best_b42 {
                map.class_renames.push((name.clone(), new_name.to_string()));
                class_rename_old.insert(name.clone());
            } else {
                map.removed_no_replacement.push(RemovedApi { kind: "class".to_string(), name: name.clone() });
            }
        } else {
            map.removed_no_replacement.push(RemovedApi { kind: "class".to_string(), name: name.clone() });
        }
    }

    // ── Lua class renames ────────────────────────────────────────────────────
    for (name, b41_cls) in &b41.lua_classes {
        if b42_lua_names.contains(name.as_str()) {
            continue;
        }

        if let Some(candidates) = b42_lua_by_suffix.get(name.as_str()) {
            if candidates.len() == 1 {
                map.class_renames.push((name.clone(), candidates[0].to_string()));
                continue;
            }
        }

        let b41_methods: HashSet<&str> = b41_cls.methods.iter()
            .map(|m| m.name.as_str())
            .filter(|n| !common_inherited.contains(n))
            .collect();
        if b41_methods.is_empty() || b41_methods.len() < 3 {
            map.removed_no_replacement.push(RemovedApi { kind: "class".to_string(), name: name.clone() });
            continue;
        }

        let mut best_score = 0.0f64;
        let mut best_b42: Option<&str> = None;

        for (b42_name, b42_methods_set) in &b42_lua_methods {
            if b41_lua_names.contains(b42_name) {
                continue;
            }
            let overlap = b41_methods.intersection(b42_methods_set).count() as f64;
            let score = overlap / b41_methods.len() as f64;
            if score > best_score {
                best_score = score;
                best_b42 = Some(b42_name);
            }
        }

        if best_score >= 0.80 {
            if let Some(new_name) = best_b42 {
                map.class_renames.push((name.clone(), new_name.to_string()));
            } else {
                map.removed_no_replacement.push(RemovedApi { kind: "class".to_string(), name: name.clone() });
            }
        } else {
            map.removed_no_replacement.push(RemovedApi { kind: "class".to_string(), name: name.clone() });
        }
    }

    // ── Method renames within surviving classes ──────────────────────────────
    // For classes that exist in *both* B41 and B42, detect methods that were
    // removed and have a one-to-one match on parameter count with a new method.
    for (class_name, b41_cls) in &b41.java_classes {
        let b42_cls = match b42.java_classes.get(class_name.as_str()) {
            Some(c) => c,
            None => continue,
        };
        collect_method_renames(class_name, &b41_cls.methods, &b42_cls.methods, &mut map);
    }
    for (class_name, b41_cls) in &b41.lua_classes {
        let b42_cls = match b42.lua_classes.get(class_name.as_str()) {
            Some(c) => c,
            None => continue,
        };
        collect_method_renames(class_name, &b41_cls.methods, &b42_cls.methods, &mut map);
    }

    // ── Methods with only param changes (both names exist in B42) ───────────
    for (class_name, b41_cls) in &b41.java_classes {
        let b42_cls = match b42.java_classes.get(class_name.as_str()) {
            Some(c) => c,
            None => continue,
        };
        detect_param_changes(class_name, &b41_cls.methods, &b42_cls.methods, &mut map);
    }
    for (class_name, b41_cls) in &b41.lua_classes {
        let b42_cls = match b42.lua_classes.get(class_name.as_str()) {
            Some(c) => c,
            None => continue,
        };
        detect_param_changes(class_name, &b41_cls.methods, &b42_cls.methods, &mut map);
    }

    // ── Methods removed with no replacement (in surviving classes) ───────────
    let method_rename_keys: HashSet<(&str, &str)> = map.method_renames.iter()
        .map(|mr| (mr.class_name.as_str(), mr.old_method.as_str()))
        .collect();

    for (class_name, b41_cls) in &b41.java_classes {
        let b42_cls = match b42.java_classes.get(class_name.as_str()) {
            Some(c) => c,
            None => continue,
        };
        let b42_method_names: HashSet<&str> = b42_cls.methods.iter().map(|m| m.name.as_str()).collect();
        for m in &b41_cls.methods {
            if !b42_method_names.contains(m.name.as_str())
                && !method_rename_keys.contains(&(class_name.as_str(), m.name.as_str()))
            {
                map.removed_no_replacement.push(RemovedApi {
                    kind: "method".to_string(),
                    name: format!("{}:{}", class_name, m.name),
                });
            }
        }
    }

    // ── Event renames ────────────────────────────────────────────────────────
    let b41_event_names: HashSet<&str> = b41.events.iter().map(|e| e.name.as_str()).collect();
    let b42_event_names: HashSet<&str> = b42.events.iter().map(|e| e.name.as_str()).collect();

    let removed_events: Vec<&str> = b41.events.iter()
        .filter(|e| !b42_event_names.contains(e.name.as_str()))
        .map(|e| e.name.as_str())
        .collect();

    let added_events: Vec<&str> = b42.events.iter()
        .filter(|e| !b41_event_names.contains(e.name.as_str()))
        .map(|e| e.name.as_str())
        .collect();

    let mut matched_events: HashSet<&str> = HashSet::new();

    for old_ev in &removed_events {
        // Find new events whose name contains the old name as a substring
        let matches: Vec<&str> = added_events.iter()
            .filter(|&&new_ev| new_ev.contains(old_ev) || old_ev.contains(new_ev))
            .copied()
            .collect();

        if matches.len() == 1 && !matched_events.contains(matches[0]) {
            map.event_renames.push((old_ev.to_string(), matches[0].to_string()));
            matched_events.insert(matches[0]);
        } else {
            map.removed_no_replacement.push(RemovedApi {
                kind: "event".to_string(),
                name: old_ev.to_string(),
            });
        }
    }

    // ── require() path renames ───────────────────────────────────────────────
    // For each class rename, look up qualified names in both snapshots and
    // derive the corresponding require() path change.
    // qualified_name format: "zombie.iso.weather.AirFront" (dot-separated)
    // require() path format:  "zombie/iso/weather/AirFront" (slash-separated)
    for (old_simple, new_simple) in &map.class_renames {
        // Look up the qualified name for the old class (Java first, then Lua)
        let old_qualified = b41.java_classes.get(old_simple.as_str())
            .map(|c| c.qualified_name.as_str())
            .or_else(|| b41.lua_classes.get(old_simple.as_str()).map(|c| c.name.as_str()));

        // Look up the qualified name for the new class
        let new_qualified = b42.java_classes.get(new_simple.as_str())
            .map(|c| c.qualified_name.as_str())
            .or_else(|| b42.lua_classes.get(new_simple.as_str()).map(|c| c.name.as_str()));

        if let (Some(old_q), Some(new_q)) = (old_qualified, new_qualified) {
            // Only generate require rename if the qualified paths actually differ
            let old_path = old_q.replace('.', "/");
            let new_path = new_q.replace('.', "/");
            if old_path != new_path {
                map.require_renames.push((old_path, new_path));
            }
        }
    }

    map
}

/// Strip string literals from a Lua line to avoid false positives inside quotes.
/// Replaces content inside "..." and '...' with spaces (preserving length for position tracking).
fn strip_lua_strings(line: &str) -> String {
    let mut result = String::with_capacity(line.len());
    let mut in_string: Option<char> = None;
    let mut prev = '\0';

    for ch in line.chars() {
        match in_string {
            None => {
                if ch == '"' || ch == '\'' {
                    in_string = Some(ch);
                    result.push(' ');
                } else {
                    result.push(ch);
                }
            }
            Some(delim) => {
                if ch == delim && prev != '\\' {
                    in_string = None;
                }
                result.push(' ');
            }
        }
        prev = ch;
    }
    result
}

fn common_prefix_len(a: &str, b: &str) -> usize {
    a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count()
}

fn common_suffix_len(a: &str, b: &str) -> usize {
    a.chars().rev().zip(b.chars().rev()).take_while(|(x, y)| x == y).count()
}

/// Build `suffix → [full_name]` map: last `.`-segment → full dotted name.
fn build_suffix_map<'a, V>(map: &'a indexmap::IndexMap<String, V>) -> HashMap<&'a str, Vec<&'a str>> {
    let mut out: HashMap<&'a str, Vec<&'a str>> = HashMap::new();
    for name in map.keys() {
        let suffix = name.rsplit('.').next().unwrap_or(name.as_str());
        out.entry(suffix).or_default().push(name.as_str());
    }
    out
}

/// Detect method renames within a single class.
///
/// A rename is recorded only when:
/// * The old method is absent from B42.
/// * Exactly one new B42 method matches the *same* parameter count.
/// * The new method name did not already exist in B41 (prevents false positives
///   like a common getter being confused with an unrelated new method).
fn collect_method_renames(
    class_name: &str,
    b41_methods: &[Method],
    b42_methods: &[Method],
    map: &mut MigrationMap,
) {
    let b41_names: HashSet<&str> = b41_methods.iter().map(|m| m.name.as_str()).collect();
    let b42_names: HashSet<&str> = b42_methods.iter().map(|m| m.name.as_str()).collect();

    // New methods in B42 (not in B41), grouped by param count
    let mut new_by_param: HashMap<usize, Vec<&str>> = HashMap::new();
    for m in b42_methods {
        if !b41_names.contains(m.name.as_str()) {
            new_by_param.entry(m.params.len()).or_default().push(m.name.as_str());
        }
    }

    for old_m in b41_methods {
        if b42_names.contains(old_m.name.as_str()) {
            continue; // still exists
        }
        let param_count = old_m.params.len();
        let candidates = new_by_param.get(&param_count).map(|v| v.as_slice()).unwrap_or(&[]);
        if candidates.len() == 1 {
            // Require name similarity to avoid false positives like reverse → fromString
            let old_lower = old_m.name.to_lowercase();
            let new_lower = candidates[0].to_lowercase();
            let similar = old_lower.contains(&new_lower)
                || new_lower.contains(&old_lower)
                || common_prefix_len(&old_lower, &new_lower) >= 3
                || common_suffix_len(&old_lower, &new_lower) >= 4;
            if similar {
                map.method_renames.push(MethodRename {
                    class_name: class_name.to_string(),
                    old_method: old_m.name.clone(),
                    new_method: candidates[0].to_string(),
                });
            }
        }
    }
}

/// Detect methods that exist in both versions but have different param counts.
fn detect_param_changes(
    class_name: &str,
    b41_methods: &[Method],
    b42_methods: &[Method],
    map: &mut MigrationMap,
) {
    // Build a map of b42 method name → ALL overload param counts
    let mut b42_params: HashMap<&str, Vec<usize>> = HashMap::new();
    for m in b42_methods {
        b42_params.entry(m.name.as_str()).or_default().push(m.params.len());
    }

    // Group B41 methods by name too
    let mut b41_params: HashMap<&str, Vec<usize>> = HashMap::new();
    for m in b41_methods {
        b41_params.entry(m.name.as_str()).or_default().push(m.params.len());
    }

    for (method_name, b41_counts) in &b41_params {
        if let Some(b42_counts) = b42_params.get(method_name) {
            // Only flag if NO B41 param count matches ANY B42 param count
            // (i.e., all overloads changed)
            let any_match = b41_counts.iter().any(|c| b42_counts.contains(c));
            if !any_match {
                if !map.param_changes.iter().any(|pc|
                    pc.class_name == class_name && pc.method_name == *method_name)
                {
                    map.param_changes.push(ParamChange {
                        class_name: class_name.to_string(),
                        method_name: method_name.to_string(),
                        b41_param_count: b41_counts[0],
                        b42_param_count: b42_counts[0],
                    });
                }
            }
        }
    }
}

// ─── 2. Mod scanner ───────────────────────────────────────────────────────────

/// Scan a block of Lua source for local variable aliases that refer to known
/// class instances.  Returns a map from alias name → class name.
///
/// Detected patterns:
/// * `local GM = getGameTime()`      → alias `GM` for class `GameTime`
/// * `local x = SomeClass:new()`     → alias `x` for `SomeClass`
/// * `local x = SomeClass.getInstance()` → alias `x` for `SomeClass`
pub fn scan_aliases(content: &str) -> HashMap<String, String> {
    let mut aliases: HashMap<String, String> = HashMap::new();

    // Pattern 1: local alias = getSomeClass()  — class name = stripped "get" prefix
    let get_pattern = Regex::new(r"local\s+(\w+)\s*=\s*get(\w+)\s*\(")
        .expect("valid regex");

    // Pattern 2: local alias = ClassName:new(...)
    let new_pattern = Regex::new(r"local\s+(\w+)\s*=\s*(\w+)\s*:\s*new\s*\(")
        .expect("valid regex");

    // Pattern 3: local alias = ClassName.getInstance(...)
    let instance_pattern = Regex::new(r"local\s+(\w+)\s*=\s*(\w+)\s*\.\s*getInstance\s*\(")
        .expect("valid regex");

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("--") {
            continue;
        }

        if let Some(caps) = get_pattern.captures(line) {
            aliases.insert(caps[1].to_string(), caps[2].to_string());
        }
        if let Some(caps) = new_pattern.captures(line) {
            aliases.insert(caps[1].to_string(), caps[2].to_string());
        }
        if let Some(caps) = instance_pattern.captures(line) {
            aliases.insert(caps[1].to_string(), caps[2].to_string());
        }
    }

    aliases
}

/// Scan all `.lua` files under `mod_path` and return every deprecated API usage.
///
/// Each usage is annotated with its replacement (if known) and whether it can
/// be auto-fixed.
///
/// Before pattern-matching, each file is scanned for local variable aliases
/// (e.g. `local GM = getGameTime()`).  When an alias-based call like
/// `GM:getTimeOfDay()` is found, it is reported as if the original class name
/// had been used (e.g. `GameTime:getTimeOfDay`).
pub fn scan_mod_for_updates(mod_path: &Path, map: &MigrationMap) -> Result<Vec<DeprecatedUsage>> {
    let mut usages = Vec::new();

    // Pre-compile all the patterns we need
    let patterns = compile_patterns(map);

    for entry in WalkDir::new(mod_path)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().map(|x| x == "lua").unwrap_or(false))
    {
        let path = entry.path();
        let rel_path = path.strip_prefix(mod_path)
            .unwrap_or(path)
            .to_string_lossy()
            .to_string();

        let content = std::fs::read_to_string(path)
            .with_context(|| format!("reading {:?}", path))?;

        // First pass: collect local aliases for this file.
        let aliases = scan_aliases(&content);

        // Build per-alias substitution regexes: `alias[.:]` → `ClassName[.:]`
        // Used only for detection; the original source is never modified here.
        let alias_patterns: Vec<(Regex, String)> = aliases.iter()
            .filter_map(|(alias, class)| {
                let re = Regex::new(&format!(r"\b{}([.:])", regex::escape(alias))).ok()?;
                Some((re, class.clone()))
            })
            .collect();

        for (line_no, line) in content.lines().enumerate() {
            let line_no = line_no as u32 + 1;

            // Fix #1: Skip Lua comments
            if line.trim_start().starts_with("--") {
                continue;
            }

            // Fix #2b: Strip string literals before matching to avoid FP inside quotes
            let code_only = strip_lua_strings(line);

            // Produce an alias-expanded version of the line for pattern matching.
            let expanded_line = if alias_patterns.is_empty() {
                line.to_string()
            } else {
                let mut s = line.to_string();
                for (re, class_name) in &alias_patterns {
                    let replacement = format!("{}$1", class_name);
                    s = re.replace_all(&s, replacement.as_str()).to_string();
                }
                s
            };

            for p in &patterns {
                // require_rename patterns MUST match inside strings (that's where require paths are)
                let match_target = if p.category == "require_rename" { line } else { &code_only };
                if p.regex.is_match(match_target)
                    || (!alias_patterns.is_empty() && p.regex.is_match(&expanded_line))
                {
                    usages.push(DeprecatedUsage {
                        file: rel_path.clone(),
                        line: line_no,
                        old_api: p.old_api.clone(),
                        replacement: p.replacement.clone(),
                        auto_fixable: p.auto_fixable,
                        category: p.category.clone(),
                    });
                }
            }
        }
    }

    Ok(usages)
}

struct Pattern {
    regex: Regex,
    old_api: String,
    replacement: Option<String>,
    auto_fixable: bool,
    category: String,
}

/// Fix #11: Auto-detect whether a name is too common/short to safely auto-rename.
fn is_common_word(name: &str) -> bool {
    const COMMON: &[&str] = &[
        "Time", "Debug", "Part", "Mod", "Stage", "Seeds", "Layout", "Season",
        "Action", "State", "Color", "Location", "Type", "XP", "Perk", "Perks",
        "Position", "Flare", "ColorRGB", "Item", "Map", "Table", "Error",
        "Event", "Key", "Value", "Node", "Group", "Zone", "Area", "Region",
        "Slot", "Stack", "Queue", "Set", "List", "Data", "Info", "Config",
        "Option", "Result", "Handle", "View", "Style", "Font", "Image",
        "Sound", "Music", "Light", "Fire", "Water", "Door", "Wall", "Floor",
        "Window", "Room", "World", "Cell", "Chunk", "Block", "Tile",
    ];
    COMMON.contains(&name) || name.len() <= 4 || name.chars().all(|c| c.is_lowercase())
}

fn compile_patterns(map: &MigrationMap) -> Vec<Pattern> {
    let mut patterns = Vec::new();

    // Fix #5 + #11: ALL class renames require method-call context (ClassName. or ClassName:)
    // and skip auto-detected common words
    for (old, new) in &map.class_renames {
        if is_common_word(old) {
            continue;
        }
        let escaped = regex::escape(old);
        // Fix #5: Require method call context to avoid false positives
        let pattern = format!(r"\b{}[.:]", escaped);
        if let Ok(re) = Regex::new(&pattern) {
            patterns.push(Pattern {
                regex: re,
                old_api: old.clone(),
                replacement: Some(new.clone()),
                auto_fixable: true,
                category: "class_rename".to_string(),
            });
        }
    }

    // Method renames – match `ClassName:old_method` or `ClassName.old_method`
    for mr in &map.method_renames {
        let escaped_class  = regex::escape(&mr.class_name);
        let escaped_method = regex::escape(&mr.old_method);
        let pattern = format!(r"\b{}[.:]{}\b", escaped_class, escaped_method);
        if let Ok(re) = Regex::new(&pattern) {
            let old_api = format!("{}:{}", mr.class_name, mr.old_method);
            let replacement = format!("{}:{}", mr.class_name, mr.new_method);
            patterns.push(Pattern {
                regex: re,
                old_api,
                replacement: Some(replacement),
                auto_fixable: true,
                category: "method_rename".to_string(),
            });
        }
    }

    // Event renames – `Events.OldName`
    for (old, new) in &map.event_renames {
        let escaped = regex::escape(old);
        let pattern = format!(r"\bEvents\.{}\b", escaped);
        if let Ok(re) = Regex::new(&pattern) {
            patterns.push(Pattern {
                regex: re,
                old_api: format!("Events.{}", old),
                replacement: Some(format!("Events.{}", new)),
                auto_fixable: true,
                category: "event_rename".to_string(),
            });
        }
    }

    // Removed classes (no replacement) — context-aware matching, skip common words
    for removed in &map.removed_no_replacement {
        if removed.kind == "class" {
            if is_common_word(&removed.name) {
                continue;
            }
            let escaped = regex::escape(&removed.name);
            // Fix #5: require method-call context for removed classes too
            if let Ok(re) = Regex::new(&format!(r"\b{}[.:]", escaped)) {
                patterns.push(Pattern {
                    regex: re,
                    old_api: removed.name.clone(),
                    replacement: None,
                    auto_fixable: false,
                    category: "class_removed".to_string(),
                });
            }
        }
        if removed.kind == "method" {
            // Format is "ClassName:method"
            let parts: Vec<&str> = removed.name.splitn(2, ':').collect();
            if parts.len() == 2 {
                let escaped_cls = regex::escape(parts[0]);
                let escaped_mth = regex::escape(parts[1]);
                let pattern = format!(r"\b{}[.:]{}\b", escaped_cls, escaped_mth);
                if let Ok(re) = Regex::new(&pattern) {
                    patterns.push(Pattern {
                        regex: re,
                        old_api: removed.name.clone(),
                        replacement: None,
                        auto_fixable: false,
                        category: "method_removed".to_string(),
                    });
                }
            }
        }
        if removed.kind == "event" {
            let escaped = regex::escape(&removed.name);
            let pattern = format!(r"\bEvents\.{}\b", escaped);
            if let Ok(re) = Regex::new(&pattern) {
                patterns.push(Pattern {
                    regex: re,
                    old_api: format!("Events.{}", removed.name),
                    replacement: None,
                    auto_fixable: false,
                    category: "event_removed".to_string(),
                });
            }
        }
    }

    // Param changes – flag the call site for review (not auto-fixable)
    for pc in &map.param_changes {
        let escaped_cls = regex::escape(&pc.class_name);
        let escaped_mth = regex::escape(&pc.method_name);
        let pattern = format!(r"\b{}[.:]{}\b", escaped_cls, escaped_mth);
        if let Ok(re) = Regex::new(&pattern) {
            let old_api = format!("{}:{}", pc.class_name, pc.method_name);
            let note = format!(
                "{} param count changed {} → {}",
                old_api, pc.b41_param_count, pc.b42_param_count
            );
            patterns.push(Pattern {
                regex: re,
                old_api,
                replacement: Some(note),
                auto_fixable: false,
                category: "param_change".to_string(),
            });
        }
    }

    // require() path renames – match require("old/path"), require "old/path", require 'old/path'
    for (old_path, new_path) in &map.require_renames {
        // Escape the path for use in a regex (slashes are not special but let's be safe)
        let escaped = regex::escape(old_path);
        // Match: require followed by optional whitespace, then the path in quotes or parens+quotes
        let pattern = format!(r#"require\s*[(]?\s*["']{escaped}["']"#);
        if let Ok(re) = Regex::new(&pattern) {
            patterns.push(Pattern {
                regex: re,
                old_api: format!("require \"{}\"", old_path),
                replacement: Some(format!("require \"{}\"", new_path)),
                auto_fixable: true,
                category: "require_rename".to_string(),
            });
        }
    }

    patterns
}

// ─── 3. Auto-transformer ──────────────────────────────────────────────────────

/// Recursively copy a directory tree from `src` to `dst`.
fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    std::fs::create_dir_all(dst)
        .with_context(|| format!("creating backup dir {:?}", dst))?;

    for entry in WalkDir::new(src)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        let rel = entry.path().strip_prefix(src)
            .with_context(|| format!("stripping prefix {:?} from {:?}", src, entry.path()))?;
        let target = dst.join(rel);

        if entry.file_type().is_dir() {
            std::fs::create_dir_all(&target)
                .with_context(|| format!("creating dir {:?}", target))?;
        } else {
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("creating parent dir {:?}", parent))?;
            }
            std::fs::copy(entry.path(), &target)
                .with_context(|| format!("copying {:?} → {:?}", entry.path(), target))?;
        }
    }

    Ok(())
}

/// Apply all safe mechanical migrations to a mod directory.
///
/// * When `dry_run` is `true`, no files are written; changes are only reported.
/// * When `dry_run` is `false`, the entire mod directory is backed up to
///   `<mod_path>.b41bak/` (once, before any file is touched) and then
///   modified files are written in-place.
pub fn apply_migrations(
    mod_path: &Path,
    map: &MigrationMap,
    dry_run: bool,
) -> Result<MigrationResult> {
    let mut result = MigrationResult::default();

    // Atomic backup: copy the entire mod directory once before touching anything.
    if !dry_run {
        let backup_dir = mod_path.with_extension("b41bak");
        if !backup_dir.exists() {
            copy_dir_recursive(mod_path, &backup_dir)?;
            eprintln!("Backup created at {:?}", backup_dir);
        }
    }

    // First do a full scan to collect everything
    let all_usages = scan_mod_for_updates(mod_path, map)?;

    // Separate auto-fixable from manual
    let (fixable, manual): (Vec<_>, Vec<_>) = all_usages.into_iter().partition(|u| u.auto_fixable);
    result.manual_review = manual;

    // Group auto-fixable usages by file
    let mut by_file: HashMap<String, Vec<DeprecatedUsage>> = HashMap::new();
    for u in fixable {
        by_file.entry(u.file.clone()).or_default().push(u);
    }

    // Build replacement pairs (old_api → replacement) for quick lookup
    let replacements: HashMap<&str, &str> = {
        let mut h = HashMap::new();
        for (old, new) in &map.class_renames {
            h.insert(old.as_str(), new.as_str());
        }
        for mr in &map.method_renames {
            // We need owned strings; build them outside and store refs.
            // Instead, handle method replacements inline during file processing.
            let _ = mr; // handled below
        }
        for (old, new) in &map.event_renames {
            h.insert(old.as_str(), new.as_str());
        }
        h
    };

    // Build all replacement pairs as owned strings
    // Use is_common_word() for consistent filtering (fix #11)
    let mut all_replacements: Vec<(String, String)> = Vec::new();
    for (old, new) in &map.class_renames {
        if is_common_word(old) {
            continue;
        }
        all_replacements.push((old.clone(), new.clone()));
    }
    for mr in &map.method_renames {
        // Replace `ClassName:old_method` and `ClassName.old_method`
        let old_colon = format!("{}:{}", mr.class_name, mr.old_method);
        let new_colon = format!("{}:{}", mr.class_name, mr.new_method);
        all_replacements.push((old_colon, new_colon));

        let old_dot = format!("{}.{}", mr.class_name, mr.old_method);
        let new_dot = format!("{}.{}", mr.class_name, mr.new_method);
        all_replacements.push((old_dot, new_dot));
    }
    for (old, new) in &map.event_renames {
        let old_full = format!("Events.{}", old);
        let new_full = format!("Events.{}", new);
        all_replacements.push((old_full, new_full));
    }

    // Suppress compiler warning - replacements map isn't used after this
    drop(replacements);

    for lua_file in WalkDir::new(mod_path)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().map(|x| x == "lua").unwrap_or(false))
    {
        let path = lua_file.path();
        let rel_path = path.strip_prefix(mod_path)
            .unwrap_or(path)
            .to_string_lossy()
            .to_string();

        let original = std::fs::read_to_string(path)
            .with_context(|| format!("reading {:?}", path))?;

        result.files_scanned += 1;

        let (new_content, changes) = apply_replacements_to_source(
            &original,
            &rel_path,
            &all_replacements,
        );

        if !changes.is_empty() {
            if !dry_run {
                // The whole-directory backup has already been created above.
                // Write the updated file in-place.
                std::fs::write(path, &new_content)
                    .with_context(|| format!("writing {:?}", path))?;
            }
            result.files_modified += 1;
            result.changes_applied.extend(changes);
        }
    }

    Ok(result)
}

/// Apply a list of `(old, new)` text replacements to Lua source, returning
/// the updated content and a list of recorded changes (with line numbers).
///
/// Replacements are applied in a single pass per line; more specific (longer)
/// patterns are tried first so that method patterns (`Class:method`) are
/// Fix #2: Use regex for word-boundary-aware replacements instead of String::replace.
/// Fix #4: Single-pass regex replacement avoids chaining issues.
/// Fix #1: Skips Lua comment lines.
fn apply_replacements_to_source(
    source: &str,
    file: &str,
    replacements: &[(String, String)],
) -> (String, Vec<AppliedChange>) {
    // Compile regex patterns sorted longest-first (method renames before class renames)
    let mut sorted: Vec<&(String, String)> = replacements.iter().collect();
    sorted.sort_by(|a, b| b.0.len().cmp(&a.0.len()));

    let mut compiled: Vec<(Regex, &str, &str, bool)> = Vec::new(); // (regex, old, new, is_class_rename)
    for (old, new) in &sorted {
        let is_class = !old.contains(':') && !old.contains('.') && !old.starts_with("Events.");
        let pattern = if is_class {
            // Class rename: capture trailing . or : to preserve it
            format!(r"\b{}([.:])", regex::escape(old))
        } else {
            format!(r"\b{}\b", regex::escape(old))
        };
        if let Ok(re) = Regex::new(&pattern) {
            compiled.push((re, old, new, is_class));
        }
    }

    let mut changes = Vec::new();
    let mut new_lines = Vec::new();

    for (line_no, line) in source.lines().enumerate() {
        let line_no = line_no as u32 + 1;

        // Fix #1: Skip Lua comment lines
        if line.trim_start().starts_with("--") {
            new_lines.push(line.to_string());
            continue;
        }

        let mut current = line.to_string();
        // Match against string-stripped version to avoid FP inside quotes
        let code_only = strip_lua_strings(&current);

        for (re, old, new, is_class) in &compiled {
            if re.is_match(&code_only) {
                let replaced = if *is_class {
                    // Preserve the captured . or : separator
                    re.replace_all(&current, format!("{}$1", new).as_str()).to_string()
                } else {
                    re.replace_all(&current, *new).to_string()
                };
                if replaced != current {
                    changes.push(AppliedChange {
                        file: file.to_string(),
                        line: line_no,
                        old_text: old.to_string(),
                        new_text: new.to_string(),
                        category: infer_category(old),
                    });
                    current = replaced;
                }
            }
        }

        new_lines.push(current);
    }

    let mut result = new_lines.join("\n");
    if source.ends_with('\n') {
        result.push('\n');
    }

    (result, changes)
}

fn infer_category(old: &str) -> String {
    if old.starts_with("Events.") {
        "event_rename".to_string()
    } else if old.contains(':') || old.contains('.') {
        "method_rename".to_string()
    } else {
        "class_rename".to_string()
    }
}

// ─── 4. CLI helper (called from main.rs) ─────────────────────────────────────

/// Print a single applied change with N lines of surrounding context from the
/// original file content.
///
/// Output format:
/// ```
///   path/to/file.lua:42  [class_rename]  OldClass → NewClass
///     40 |   local x = {}
///     41 |   x.type = "foo"
///   > 42 |   local cp = OldClass:new()
///     43 |   cp:apply(item)
///     44 |   return cp
/// ```
pub fn print_change_with_context(file_content: &str, line: u32, context: u32, change: &AppliedChange) {
    println!(
        "  {}:{:<4}  [{}]  {} \u{2192} {}",
        change.file, change.line, change.category, change.old_text, change.new_text
    );

    if context == 0 {
        return;
    }

    let lines: Vec<&str> = file_content.lines().collect();
    let total = lines.len() as u32;

    // line is 1-based
    let first = line.saturating_sub(context).max(1);
    let last  = (line + context).min(total);

    for ln in first..=last {
        let idx = (ln - 1) as usize;
        let text = lines.get(idx).copied().unwrap_or("");
        if ln == line {
            println!("  > {:>4} |  {}", ln, text);
        } else {
            println!("    {:>4} |  {}", ln, text);
        }
    }
}

// ─── 5. Known-migrations support ─────────────────────────────────────────────

/// Load a `known-migrations.json` file that supplements the auto-detected map.
///
/// The file format mirrors `MigrationMap` but uses a friendlier JSON layout:
/// ```json
/// {
///   "class_renames": [["OldClass", "NewClass"]],
///   "method_renames": [{"class_name": "IsoPlayer", "old_method": "oldFn", "new_method": "newFn"}],
///   "event_renames": [["WeaponSwing", "OnWeaponSwing"]],
///   "notes": {"getSpecificPlayer": "Use the player param from callbacks instead"}
/// }
/// ```
pub fn load_known_migrations(path: &Path) -> Result<MigrationMap> {
    let json = std::fs::read_to_string(path)
        .with_context(|| format!("reading known-migrations {:?}", path))?;
    serde_json::from_str::<MigrationMap>(&json)
        .with_context(|| format!("parsing known-migrations {:?}", path))
}

/// Merge `known` migrations into `auto_map`, avoiding exact duplicates.
///
/// * class_renames, event_renames, require_renames: append if not already present.
/// * method_renames: append if (class_name, old_method) pair is not already present.
/// * removed_no_replacement: append if (kind, name) pair is not already present.
/// * param_changes: append if (class_name, method_name) pair is not already present.
/// * notes: merge (known entries overwrite auto entries with the same key).
pub fn merge_migration_maps(auto_map: &mut MigrationMap, known: &MigrationMap) {
    // Build owned sets first (avoids borrow-checker conflicts when we push below).

    // class_renames
    let existing_cr: HashSet<(String, String)> = auto_map.class_renames.iter()
        .map(|(o, n)| (o.clone(), n.clone()))
        .collect();
    for (old, new) in &known.class_renames {
        if !existing_cr.contains(&(old.clone(), new.clone())) {
            auto_map.class_renames.push((old.clone(), new.clone()));
        }
    }

    // method_renames
    let existing_mr: HashSet<(String, String)> = auto_map.method_renames.iter()
        .map(|mr| (mr.class_name.clone(), mr.old_method.clone()))
        .collect();
    for mr in &known.method_renames {
        if !existing_mr.contains(&(mr.class_name.clone(), mr.old_method.clone())) {
            auto_map.method_renames.push(mr.clone());
        }
    }

    // event_renames
    let existing_er: HashSet<(String, String)> = auto_map.event_renames.iter()
        .map(|(o, n)| (o.clone(), n.clone()))
        .collect();
    for (old, new) in &known.event_renames {
        if !existing_er.contains(&(old.clone(), new.clone())) {
            auto_map.event_renames.push((old.clone(), new.clone()));
        }
    }

    // require_renames
    let existing_rr: HashSet<(String, String)> = auto_map.require_renames.iter()
        .map(|(o, n)| (o.clone(), n.clone()))
        .collect();
    for (old, new) in &known.require_renames {
        if !existing_rr.contains(&(old.clone(), new.clone())) {
            auto_map.require_renames.push((old.clone(), new.clone()));
        }
    }

    // removed_no_replacement
    let existing_rm: HashSet<(String, String)> = auto_map.removed_no_replacement.iter()
        .map(|r| (r.kind.clone(), r.name.clone()))
        .collect();
    for r in &known.removed_no_replacement {
        if !existing_rm.contains(&(r.kind.clone(), r.name.clone())) {
            auto_map.removed_no_replacement.push(r.clone());
        }
    }

    // param_changes
    let existing_pc: HashSet<(String, String)> = auto_map.param_changes.iter()
        .map(|pc| (pc.class_name.clone(), pc.method_name.clone()))
        .collect();
    for pc in &known.param_changes {
        if !existing_pc.contains(&(pc.class_name.clone(), pc.method_name.clone())) {
            auto_map.param_changes.push(pc.clone());
        }
    }

    // notes: known entries overwrite auto entries
    for (key, val) in &known.notes {
        auto_map.notes.insert(key.clone(), val.clone());
    }
}

/// Entry point for the `update-mod` subcommand.
pub fn cmd_update_mod(
    mod_path: &Path,
    old_snapshot: &Path,
    new_snapshot: &Path,
    dry_run: bool,
    apply: bool,
    save_map: Option<&Path>,
    load_map: Option<&Path>,
    context: u32,
    known_migrations: Option<&Path>,
) -> Result<()> {
    // ── Build / load migration map ──────────────────────────────────────────
    let mut map = if let Some(map_path) = load_map {
        eprintln!("Loading migration map from {:?}...", map_path);
        let json = std::fs::read_to_string(map_path)
            .with_context(|| format!("reading migration map {:?}", map_path))?;
        serde_json::from_str::<MigrationMap>(&json)
            .with_context(|| format!("parsing migration map {:?}", map_path))?
    } else {
        eprintln!("Loading B41 snapshot from {:?}...", old_snapshot);
        let b41 = crate::output::load_snapshot_json(old_snapshot)?;
        eprintln!("Loading B42 snapshot from {:?}...", new_snapshot);
        let b42 = crate::output::load_snapshot_json(new_snapshot)?;

        eprintln!("Generating migration map ({} → {})...", b41.version, b42.version);
        generate_migration_map(&b41, &b42)
    };

    // ── Merge known-migrations if supplied or auto-detected beside snapshots ─
    let known_path = known_migrations
        .map(|p| p.to_path_buf())
        .or_else(|| {
            // Auto-detect: look for known-migrations.json next to the old snapshot
            let candidate = old_snapshot.with_file_name("known-migrations.json");
            if candidate.exists() { Some(candidate) } else { None }
        });

    if let Some(kpath) = known_path {
        eprintln!("Loading known-migrations from {:?}...", kpath);
        let known = load_known_migrations(&kpath)?;
        eprintln!(
            "  Known migrations: {} class renames, {} method renames, {} event renames, {} notes",
            known.class_renames.len(), known.method_renames.len(),
            known.event_renames.len(), known.notes.len()
        );
        merge_migration_maps(&mut map, &known);
    }

    eprintln!(
        "Migration map: {} class renames, {} method renames, {} event renames, {} removed, {} param changes, {} require renames",
        map.class_renames.len(),
        map.method_renames.len(),
        map.event_renames.len(),
        map.removed_no_replacement.len(),
        map.param_changes.len(),
        map.require_renames.len(),
    );

    // ── Optionally persist the map ──────────────────────────────────────────
    if let Some(map_path) = save_map {
        let json = serde_json::to_string_pretty(&map)
            .context("serialising migration map")?;
        std::fs::write(map_path, json)
            .with_context(|| format!("writing migration map {:?}", map_path))?;
        eprintln!("Migration map saved to {:?}", map_path);
    }

    // ── Run migrations ──────────────────────────────────────────────────────
    let run_mode = if apply && !dry_run { false } else { true }; // dry_run=true unless --apply

    if run_mode {
        eprintln!("Mode: DRY-RUN (pass --apply to write changes)");
    } else {
        eprintln!("Mode: APPLY (directory backup will be created as <mod>.b41bak/)");
    }

    let result = apply_migrations(mod_path, &map, run_mode)?;

    // ── Print report ────────────────────────────────────────────────────────
    println!("\n=== Migration Report ===");
    println!("Files scanned:   {}", result.files_scanned);
    println!("Files modified:  {}", result.files_modified);
    println!("Changes applied: {}", result.changes_applied.len());
    println!("Manual review:   {}", result.manual_review.len());

    if !result.changes_applied.is_empty() {
        println!("\n--- Auto-fixed ---");

        if context > 0 {
            // Collect file contents for context display (lazy, per-file)
            let mut file_cache: HashMap<String, String> = HashMap::new();
            for c in &result.changes_applied {
                let file_content = if let Some(cached) = file_cache.get(&c.file) {
                    cached.clone()
                } else {
                    let full_path = mod_path.join(&c.file);
                    let content = std::fs::read_to_string(&full_path)
                        .unwrap_or_default();
                    file_cache.insert(c.file.clone(), content.clone());
                    content
                };
                print_change_with_context(&file_content, c.line, context, c);
            }
        } else {
            for c in &result.changes_applied {
                println!("  {}:{:4}  [{}]  {} \u{2192} {}", c.file, c.line, c.category, c.old_text, c.new_text);
            }
        }
    }

    if !result.manual_review.is_empty() {
        println!("\n--- Manual review needed ---");
        let mut by_category: HashMap<&str, Vec<&DeprecatedUsage>> = HashMap::new();
        for u in &result.manual_review {
            by_category.entry(u.category.as_str()).or_default().push(u);
        }
        for (cat, items) in &by_category {
            println!("\n  [{}] ({} items)", cat, items.len());
            for u in items.iter().take(20) {
                let repl = u.replacement.as_deref().unwrap_or("(no replacement)");
                println!("    {}:{}  {}  \u{2192}  {}", u.file, u.line, u.old_api, repl);
            }
            if items.len() > 20 {
                println!("    ... and {} more", items.len() - 20);
            }
        }
    }

    Ok(())
}

// ─── Tests ────────────────────────────────────────────────────────────────────

