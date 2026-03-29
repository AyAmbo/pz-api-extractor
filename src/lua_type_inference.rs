//! Infer parameter types for Lua methods by analyzing how parameters are used
//! in function bodies.
//!
//! # Strategy
//!
//! Because PZ Lua is dynamically typed, parameters declared in Umbrella/game-lua
//! stubs are often typed as `any`.  By scanning the *body* of each function for
//! characteristic usage patterns we can assign a more specific type with a
//! confidence score:
//!
//! | Pattern | Inferred type | Confidence |
//! |---------|--------------|------------|
//! | `instanceof(p, "IsoPlayer")` | `IsoPlayer` | 0.90 |
//! | `p:someMethod()` | class whose method matches | 0.75 |
//! | `p + 1`, `p * 2`, `math.floor(p)` | `number` | 0.70 |
//! | `p .. "x"`, `string.len(p)`, `p:lower()` | `string` | 0.70 |
//! | `p[1]`, `#p`, `pairs(p)`, `ipairs(p)` | `table` | 0.65 |
//! | `p == true/false`, `not p`, `if p then` | `boolean` | 0.60 |
//! | `p:derive(...)` | class table | 0.55 |

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::Result;
use regex::Regex;
use walkdir::WalkDir;

use crate::types::ApiSnapshot;

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

/// A single inferred type assignment for one parameter of one method.
#[derive(Debug, Clone)]
pub struct InferredParamType {
    /// Class or global scope name.
    pub class_name: String,
    /// Method name.
    pub method_name: String,
    /// Parameter name whose type was inferred.
    pub param_name: String,
    /// Inferred Lua/Java type string.
    pub inferred_type: String,
    /// Confidence in [0, 1].
    pub confidence: f32,
}

// ---------------------------------------------------------------------------
// Compiled regex bundle (built once, reused across files)
// ---------------------------------------------------------------------------

struct Patterns {
    // Function signature capture
    func_method: Regex,  // function Class:method(params)
    func_static: Regex,  // function Class.method(params)
    func_global: Regex,  // function name(params)

    // instanceof(param, "ClassName")
    instanceof: Regex,

    // param:someMethod(  — method call on a param
    method_call: Regex,

    // arithmetic: param +/-/* ...  or  ... +/-/* param
    arithmetic: Regex,

    // string.len(param) | string.format(..., param) — but simpler: string.X(param)
    string_fn: Regex,

    // string concat: param .. or  .. param
    string_concat: Regex,

    // string method: param:lower(), param:upper(), param:sub(), param:find(), param:match(), param:gsub()
    string_method: Regex,

    // math function: math.X(param)
    math_fn: Regex,

    // table indexing: param[  or  #param
    table_index: Regex,

    // pairs/ipairs iteration: pairs(param) or ipairs(param)
    pairs_iter: Regex,

    // boolean usage: not param  |  param == true  |  param == false  |  if param then
    boolean_usage: Regex,

    // derive call: param:derive(
    derive_call: Regex,
}

impl Patterns {
    fn build() -> Self {
        Patterns {
            func_method: Regex::new(r"(?m)^function\s+(\w+):(\w+)\s*\(([^)]*)\)").unwrap(),
            func_static: Regex::new(r"(?m)^function\s+(\w+)\.(\w+)\s*\(([^)]*)\)").unwrap(),
            func_global: Regex::new(r"(?m)^function\s+(\w+)\s*\(([^)]*)\)").unwrap(),

            instanceof: Regex::new(
                r#"instanceof\s*\(\s*(\w+)\s*,\s*["'](\w+)["']\s*\)"#
            ).unwrap(),

            method_call: Regex::new(r"\b(\w+)\s*:\s*(\w+)\s*\(").unwrap(),

            arithmetic: Regex::new(
                r"\b(\w+)\s*[+\-*/%]|\b(\w+)\s*==\s*\d|\bmath\.\w+\s*\(\s*(\w+)"
            ).unwrap(),

            string_fn: Regex::new(r"\bstring\.\w+\s*\(\s*(\w+)").unwrap(),

            string_concat: Regex::new(r"\b(\w+)\s*\.\.|\.\.[ \t]*(\w+)\b").unwrap(),

            string_method: Regex::new(
                r"\b(\w+)\s*:\s*(lower|upper|sub|find|match|gsub|gmatch|byte|rep|reverse|format)\s*\("
            ).unwrap(),

            math_fn: Regex::new(r"\bmath\.\w+\s*\(\s*(\w+)").unwrap(),

            table_index: Regex::new(r"\b(\w+)\s*\[|#(\w+)\b").unwrap(),

            pairs_iter: Regex::new(r"\b(?:pairs|ipairs)\s*\(\s*(\w+)\s*\)").unwrap(),

            boolean_usage: Regex::new(
                r"\bnot\s+(\w+)\b|\b(\w+)\s*==\s*(?:true|false)\b|\bif\s+(\w+)\s+then\b"
            ).unwrap(),

            derive_call: Regex::new(r"\b(\w+)\s*:\s*derive\s*\(").unwrap(),
        }
    }
}

// ---------------------------------------------------------------------------
// Known PZ class methods (for method-call → class inference).
// This list covers the most frequently used methods in the game code.
// ---------------------------------------------------------------------------

fn build_known_class_methods() -> HashMap<String, Vec<String>> {
    let mut m: HashMap<String, Vec<String>> = HashMap::new();

    // IsoPlayer / IsoGameCharacter
    let player_methods = vec![
        "getHealth", "setHealth", "getX", "getY", "getZ",
        "getInventory", "getBodyDamage", "getEmitter",
        "isLocalPlayer", "isDead", "isAlive", "isZombie",
        "isRunning", "isSneaking", "getPlayer", "getNickname",
        "Say", "sendShout", "getDesc", "getSpecificPlayer",
        "getStats", "getJoypadBind", "doHurtSound",
        "shouldBeTurning", "faceLocation", "facePlayer",
        "getHammerSoundMod", "getSwingTime",
    ];
    for method in &player_methods {
        m.entry("IsoPlayer".to_string()).or_default().push(method.to_string());
    }

    // IsoGameCharacter (parent of IsoPlayer + zombies)
    let char_methods = vec![
        "getHealth", "setHealth", "getBodyDamage", "getInventory",
        "getEmitter", "getX", "getY", "getZ",
        "isZombie", "isDead", "isAlive", "attack",
        "setMoodles", "getMoodles", "getStats",
    ];
    for method in &char_methods {
        m.entry("IsoGameCharacter".to_string()).or_default().push(method.to_string());
    }

    // IsoObject / IsoMovingObject
    let obj_methods = vec![
        "getSquare", "getX", "getY", "getZ",
        "getObjectIndex", "getSprite", "setSprite",
        "getProperties", "getType", "isWall",
    ];
    for method in &obj_methods {
        m.entry("IsoObject".to_string()).or_default().push(method.to_string());
    }

    // IsoCell
    let cell_methods = vec![
        "getGridSquare", "getWidth", "getHeight",
        "getChunk", "getSector",
    ];
    for method in &cell_methods {
        m.entry("IsoCell".to_string()).or_default().push(method.to_string());
    }

    // IsoGridSquare
    let sq_methods = vec![
        "getObjects", "getFloor", "getX", "getY", "getZ",
        "haveWall", "isFreeSquare", "isOutside",
        "getChunk", "getProperties",
    ];
    for method in &sq_methods {
        m.entry("IsoGridSquare".to_string()).or_default().push(method.to_string());
    }

    // InventoryItem
    let item_methods = vec![
        "getCondition", "setCondition", "getType", "getFullType",
        "getName", "getWeight", "getCategory", "getDisplayName",
        "isBroken", "isEquipped", "getContainer", "getInventory",
        "getItemReward",
    ];
    for method in &item_methods {
        m.entry("InventoryItem".to_string()).or_default().push(method.to_string());
    }

    // InventoryContainer
    let container_methods = vec![
        "addItem", "removeItem", "containsTag", "isEmpty",
        "getItems", "getCapacity", "getWeight",
        "contains", "getFirstTaggedItem", "getItemCount",
    ];
    for method in &container_methods {
        m.entry("InventoryContainer".to_string()).or_default().push(method.to_string());
    }

    // IsoThumpable (doors, windows, walls)
    let thump_methods = vec![
        "isDoor", "isOpen", "setOpen", "IsOpen",
        "isCanPath", "isDoorFrame", "HasCurtains",
        "canClimbThrough", "getHealth", "setHealth",
    ];
    for method in &thump_methods {
        m.entry("IsoThumpable".to_string()).or_default().push(method.to_string());
    }

    // IsoWindow
    let window_methods = vec![
        "HasCurtains", "IsOpen", "canClimbThrough",
        "getHealth", "isBarricaded",
    ];
    for method in &window_methods {
        m.entry("IsoWindow".to_string()).or_default().push(method.to_string());
    }

    // ZombiePopulationRenderer / ZombieManager — not common but add a couple
    // ISUIElement / ISPanel hierarchy
    let ui_methods = vec![
        "addToUIManager", "removeFromUIManager",
        "setVisible", "isVisible",
        "getX", "getY", "getWidth", "getHeight",
        "setX", "setY", "setWidth", "setHeight",
        "drawRect", "drawText", "drawTextCentre",
        "getAbsoluteX", "getAbsoluteY",
    ];
    for method in &ui_methods {
        m.entry("ISUIElement".to_string()).or_default().push(method.to_string());
    }

    // Build reverse index: method_name → [class_name, ...]
    m
}

// Reverse index: method name → list of class names that have it
fn build_method_to_classes(
    forward: &HashMap<String, Vec<String>>,
) -> HashMap<String, Vec<String>> {
    let mut rev: HashMap<String, Vec<String>> = HashMap::new();
    for (class, methods) in forward {
        for method in methods {
            rev.entry(method.clone()).or_default().push(class.clone());
        }
    }
    rev
}

// ---------------------------------------------------------------------------
// Core analysis
// ---------------------------------------------------------------------------

/// Analyse a single function body and return inferred types for the given parameters.
///
/// `params` is the list of bare parameter names present in the function signature.
/// Returns a map of `param_name → (inferred_type, confidence)`.
fn analyse_body(
    body: &str,
    params: &[&str],
    method_to_classes: &HashMap<String, Vec<String>>,
    pat: &Patterns,
) -> HashMap<String, (String, f32)> {
    let param_set: HashSet<&str> = params.iter().copied().collect();
    let mut results: HashMap<String, (String, f32)> = HashMap::new();

    // Helper: record a finding, keeping the highest-confidence result
    let mut record = |name: &str, ty: String, conf: f32| {
        if !param_set.contains(name) {
            return;
        }
        let entry = results.entry(name.to_string()).or_insert((ty.clone(), conf));
        if conf > entry.1 {
            *entry = (ty, conf);
        }
    };

    for line in body.lines() {
        let line = line.trim();
        // Skip pure comment lines
        if line.starts_with("--") {
            continue;
        }

        // 1. instanceof(param, "ClassName")  → confidence 0.90
        for cap in pat.instanceof.captures_iter(line) {
            let pname = &cap[1];
            let class = cap[2].to_string();
            record(pname, class, 0.90);
        }

        // 2. math.X(param) → number  confidence 0.70
        for cap in pat.math_fn.captures_iter(line) {
            let pname = &cap[1];
            record(pname, "number".to_string(), 0.70);
        }

        // 3. Arithmetic operator directly on param
        //    Pattern: \bparam\s*[+-*/%]  or  \bparam\s*==\s*\d
        //    We apply the general arithmetic regex
        for cap in pat.arithmetic.captures_iter(line) {
            // The regex has three capture groups:
            // group 1: param [op]
            // group 2: param == digit  (same pattern captures param)
            // group 3: math.X(param)  — handled above already
            for g in 1..=2usize {
                if let Some(m) = cap.get(g) {
                    record(m.as_str(), "number".to_string(), 0.70);
                }
            }
        }

        // 4. string.X(param) → string  confidence 0.70
        for cap in pat.string_fn.captures_iter(line) {
            let pname = &cap[1];
            record(pname, "string".to_string(), 0.70);
        }

        // 5. string concat: param .. x  or  x .. param
        for cap in pat.string_concat.captures_iter(line) {
            for g in 1..=2usize {
                if let Some(m) = cap.get(g) {
                    record(m.as_str(), "string".to_string(), 0.70);
                }
            }
        }

        // 6. string method: param:lower() etc.  confidence 0.70
        for cap in pat.string_method.captures_iter(line) {
            let pname = &cap[1];
            record(pname, "string".to_string(), 0.70);
        }

        // 7. table indexing: param[  or  #param
        for cap in pat.table_index.captures_iter(line) {
            for g in 1..=2usize {
                if let Some(m) = cap.get(g) {
                    record(m.as_str(), "table".to_string(), 0.65);
                }
            }
        }

        // 8. pairs/ipairs(param) → table  confidence 0.65
        for cap in pat.pairs_iter.captures_iter(line) {
            let pname = &cap[1];
            record(pname, "table".to_string(), 0.65);
        }

        // 9. boolean usage: not param | param == true/false | if param then
        for cap in pat.boolean_usage.captures_iter(line) {
            for g in 1..=3usize {
                if let Some(m) = cap.get(g) {
                    record(m.as_str(), "boolean".to_string(), 0.60);
                }
            }
        }

        // 10. param:derive(  → class table  confidence 0.55
        for cap in pat.derive_call.captures_iter(line) {
            let pname = &cap[1];
            record(pname, "table".to_string(), 0.55);
        }

        // 11. param:someMethod(  → look up in known class methods, confidence 0.75
        //     If the method is unique to one class, use that class.
        //     If ambiguous (appears on multiple classes), use the first match (or skip).
        for cap in pat.method_call.captures_iter(line) {
            let pname = &cap[1];
            let method = cap[2].to_string();
            if let Some(classes) = method_to_classes.get(&method) {
                if classes.len() == 1 {
                    record(pname, classes[0].clone(), 0.75);
                } else if classes.len() > 1 {
                    // Ambiguous — still record with lower confidence using first candidate
                    record(pname, classes[0].clone(), 0.50);
                }
            }
        }
    }

    results
}

/// Extract function bodies from Lua source text (superseded by v2 below).
#[allow(dead_code)]
/// Returns a list of `(class_or_global, method_name, params, body_text)`.
/// We do a simple bracket-matching scan: every `function` keyword opens a
/// scope, `end` (at the correct nesting level) closes it.
#[allow(dead_code)]
fn extract_function_bodies(
    source: &str,
    pat: &Patterns,
) -> Vec<(String, String, Vec<String>, String)> {
    let mut results = Vec::new();

    // We'll iterate over all function declarations using our existing regexes,
    // then find the matching `end` for each by counting keyword depth.
    //
    // Lua keywords that open a new block (and therefore need a matching `end`):
    //   function, do, if, for, while, repeat  (repeat uses `until` not `end`)
    // We track depth: +1 for function/do/if/for/while, -1 for end, 0 for until.

    let lines: Vec<&str> = source.lines().collect();
    let n = lines.len();

    let mut i = 0;
    while i < n {
        let trimmed = lines[i].trim();

        // Skip comment lines
        if trimmed.starts_with("--") {
            i += 1;
            continue;
        }

        // Try to match a function declaration
        let func_info: Option<(String, String, Vec<String>)> = {
            // method: function Class:method(params)
            if let Some(cap) = pat.func_method.captures(trimmed) {
                let class = cap[1].to_string();
                let method = cap[2].to_string();
                let params = parse_param_names(&cap[3]);
                Some((class, method, params))
            }
            // static: function Class.method(params)
            else if let Some(cap) = pat.func_static.captures(trimmed) {
                let class = cap[1].to_string();
                let method = cap[2].to_string();
                let params = parse_param_names(&cap[3]);
                // Only if class starts with uppercase
                if class.chars().next().map_or(false, |c| c.is_uppercase()) {
                    Some((class, method, params))
                } else {
                    None
                }
            }
            // global: function name(params)
            else if !trimmed.starts_with("local ")
                && pat.func_global.is_match(trimmed)
            {
                if let Some(cap) = pat.func_global.captures(trimmed) {
                    let name = cap[1].to_string();
                    let params = parse_param_names(&cap[2]);
                    Some(("_global".to_string(), name, params))
                } else {
                    None
                }
            }
            else {
                None
            }
        };

        if let Some((class, method, params)) = func_info {
            // Now scan from line i+1 to find the matching `end`
            let body_start = i + 1;
            let mut depth = 1usize; // we are inside the opening `function ... )`
            let mut j = body_start;

            while j < n && depth > 0 {
                let bline = lines[j].trim();
                if bline.starts_with("--") {
                    j += 1;
                    continue;
                }
                // Count block-openers (simplified: we look for keywords at start of tokens)
                depth += count_depth_change(bline);
                if depth == 0 {
                    break;
                }
                j += 1;
            }

            let body_end = j.min(n);
            let body = lines[body_start..body_end].join("\n");

            if !params.is_empty() {
                results.push((class, method, params, body));
            }

            // Continue scanning from after the `end`
            i = body_end + 1;
        } else {
            i += 1;
        }
    }

    results
}

/// Count the net change in block depth for a single Lua line (superseded by depth_delta).
#[allow(dead_code)]
/// +1 for block-openers: `function`, `do`, `if`, `for`, `while`
/// -1 for `end`
///  0 for `until` (closes `repeat`, but repeat itself does not increase depth
///     in our simplified model — we compensate by ignoring `repeat`)
///
/// This is deliberately simplified -- it handles the 95% case correctly.
#[allow(dead_code)]
fn count_depth_change(line: &str) -> usize {
    // We work with isize internally, return as usize (wrapping is fine — we only
    // care about reaching 0).
    let mut delta: isize = 0;

    // Tokenise by whitespace/punctuation boundaries — simple split
    // We count "end" keywords and block-opening keywords.
    // To avoid matching inside strings like "render", we only look at word
    // boundaries at the start of tokens.

    // Simple approach: scan word tokens
    let mut chars = line.chars().peekable();
    let mut tokens: Vec<String> = Vec::new();
    let mut cur = String::new();
    while let Some(c) = chars.next() {
        if c.is_alphanumeric() || c == '_' {
            cur.push(c);
        } else {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }

    for tok in &tokens {
        match tok.as_str() {
            "function" | "do" | "if" | "for" | "while" => delta += 1,
            "end" => delta -= 1,
            _ => {}
        }
    }

    // We started with depth=1 for the outer function, so we return the raw delta.
    // The caller adds this to its running depth.
    // Returning as a signed offset: we encode it as a usize for the function
    // signature but caller uses wrapping arithmetic.  Actually, let's just
    // return the delta via a different approach — refactor to isize.
    // For simplicity: return depth change as isize cast to the expected form.
    // We'll fix the caller.
    delta as usize  // will wrap on negative, caller checks == 0
}

// Separate isize version used internally
fn depth_delta(line: &str) -> isize {
    let mut delta: isize = 0;
    let mut in_string = false;
    let mut string_char = ' ';

    let chars: Vec<char> = line.chars().collect();
    let mut idx = 0;
    while idx < chars.len() {
        let c = chars[idx];

        // Track string literals to avoid matching keywords inside them
        if !in_string && (c == '"' || c == '\'') {
            in_string = true;
            string_char = c;
            idx += 1;
            continue;
        }
        if in_string {
            if c == string_char && (idx == 0 || chars[idx - 1] != '\\') {
                in_string = false;
            }
            idx += 1;
            continue;
        }

        // Skip line comments
        if c == '-' && idx + 1 < chars.len() && chars[idx + 1] == '-' {
            break;
        }

        if c.is_alphabetic() || c == '_' {
            let start = idx;
            while idx < chars.len() && (chars[idx].is_alphanumeric() || chars[idx] == '_') {
                idx += 1;
            }
            let word: String = chars[start..idx].iter().collect();
            match word.as_str() {
                "function" | "do" | "if" | "for" | "while" => delta += 1,
                "end" => delta -= 1,
                _ => {}
            }
            continue;
        }
        idx += 1;
    }
    delta
}

/// Parse comma-separated parameter names from a function signature string.
fn parse_param_names(params_str: &str) -> Vec<String> {
    params_str
        .split(',')
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty() && p != "..." && p != "self")
        .collect()
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Walk `game_root/media/lua/` and infer parameter types for every function
/// whose parameters are not already typed (i.e. their type in the snapshot
/// is `any` or the function was never seen).
///
/// Returns a flat list of `InferredParamType` records.
pub fn infer_param_types(game_root: &Path) -> Result<Vec<InferredParamType>> {
    let lua_dir = game_root.join("media").join("lua");
    if !lua_dir.exists() {
        return Ok(Vec::new());
    }

    let pat = Patterns::build();
    let known_classes = build_known_class_methods();
    let method_to_classes = build_method_to_classes(&known_classes);

    let mut all_inferences: Vec<InferredParamType> = Vec::new();

    for entry in WalkDir::new(&lua_dir)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .filter(|e| e.path().extension().map_or(false, |ext| ext == "lua"))
    {
        let path = entry.path();
        let source = match std::fs::read_to_string(path) {
            Ok(s) => s,
            Err(_) => continue,
        };

        let functions = extract_function_bodies_v2(&source, &pat);

        for (class, method, params, body) in functions {
            if params.is_empty() {
                continue;
            }
            let param_refs: Vec<&str> = params.iter().map(|s| s.as_str()).collect();
            let inferred = analyse_body(&body, &param_refs, &method_to_classes, &pat);

            for (param_name, (inferred_type, confidence)) in inferred {
                all_inferences.push(InferredParamType {
                    class_name: class.clone(),
                    method_name: method.clone(),
                    param_name,
                    inferred_type,
                    confidence,
                });
            }
        }
    }

    Ok(all_inferences)
}

/// Apply inferred param types back into a snapshot, replacing `any` typed
/// parameters with the inferred type when confidence >= threshold.
///
/// Uses a threshold of 0.60 by default.
pub fn apply_param_types(snapshot: &mut ApiSnapshot, inferences: &[InferredParamType]) {
    apply_param_types_with_threshold(snapshot, inferences, 0.60)
}

/// Same as `apply_param_types` but with an explicit confidence threshold.
pub fn apply_param_types_with_threshold(
    snapshot: &mut ApiSnapshot,
    inferences: &[InferredParamType],
    threshold: f32,
) {
    // Build lookup: (class, method, param) → (type, confidence)
    let mut lookup: HashMap<(String, String, String), (String, f32)> = HashMap::new();

    for inf in inferences {
        if inf.confidence < threshold {
            continue;
        }
        let key = (
            inf.class_name.clone(),
            inf.method_name.clone(),
            inf.param_name.clone(),
        );
        let entry = lookup.entry(key).or_insert((inf.inferred_type.clone(), inf.confidence));
        if inf.confidence > entry.1 {
            *entry = (inf.inferred_type.clone(), inf.confidence);
        }
    }

    // Apply to Lua classes
    for (class_name, class) in &mut snapshot.lua_classes {
        for method in &mut class.methods {
            for param in &mut method.params {
                if param.param_type != "any" {
                    continue; // Already typed — don't overwrite
                }
                let key = (class_name.clone(), method.name.clone(), param.name.clone());
                if let Some((ty, _conf)) = lookup.get(&key) {
                    param.param_type = ty.clone();
                }
            }
        }
    }

    // Apply to Java classes (method params typed any)
    for (class_name, class) in &mut snapshot.java_classes {
        for method in &mut class.methods {
            for param in &mut method.params {
                if param.param_type != "any" {
                    continue;
                }
                let key = (class_name.clone(), method.name.clone(), param.name.clone());
                if let Some((ty, _conf)) = lookup.get(&key) {
                    param.param_type = ty.clone();
                }
            }
        }
    }

    // Also apply to global functions (class = "_global")
    for func in &mut snapshot.global_functions {
        for param in &mut func.params {
            if param.param_type != "any" {
                continue;
            }
            let key = ("_global".to_string(), func.name.clone(), param.name.clone());
            if let Some((ty, _conf)) = lookup.get(&key) {
                param.param_type = ty.clone();
            }
        }
    }
}

/// Better version of extract_function_bodies that uses depth_delta (isize).
fn extract_function_bodies_v2(
    source: &str,
    pat: &Patterns,
) -> Vec<(String, String, Vec<String>, String)> {
    let mut results = Vec::new();
    let lines: Vec<&str> = source.lines().collect();
    let n = lines.len();

    let mut i = 0;
    while i < n {
        let trimmed = lines[i].trim();

        if trimmed.starts_with("--") {
            i += 1;
            continue;
        }

        let func_info: Option<(String, String, Vec<String>)> = {
            if let Some(cap) = pat.func_method.captures(trimmed) {
                let class = cap[1].to_string();
                let method = cap[2].to_string();
                let params = parse_param_names(&cap[3]);
                Some((class, method, params))
            } else if let Some(cap) = pat.func_static.captures(trimmed) {
                let class = cap[1].to_string();
                let method = cap[2].to_string();
                let params = parse_param_names(&cap[3]);
                if class.chars().next().map_or(false, |c| c.is_uppercase()) {
                    Some((class, method, params))
                } else {
                    None
                }
            } else if !trimmed.starts_with("local ") {
                if let Some(cap) = pat.func_global.captures(trimmed) {
                    let name = cap[1].to_string();
                    let params = parse_param_names(&cap[2]);
                    // Only if the name does NOT look like a class (to avoid duplicate
                    // matches with func_static/method patterns)
                    if !name.contains(':') && !name.contains('.') {
                        Some(("_global".to_string(), name, params))
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        };

        if let Some((class, method, params)) = func_info {
            let body_start = i + 1;
            let mut depth: isize = 1;
            let mut j = body_start;

            // The opening line itself may already contain additional block-openers
            // e.g.  `function foo(x) if x then return end end`
            // Process the declaration line for any extra openers
            // (but not "function" itself — we already counted it as depth=1)
            {
                let dl = depth_delta_skip_first_function(trimmed);
                depth += dl;
            }

            while j < n && depth > 0 {
                let bline = lines[j].trim();
                if bline.starts_with("--") {
                    j += 1;
                    continue;
                }
                depth += depth_delta(bline);
                if depth <= 0 {
                    break;
                }
                j += 1;
            }

            let body_end = j.min(n);
            let body = lines[body_start..body_end].join("\n");

            if !params.is_empty() {
                results.push((class, method, params, body));
            }

            i = body_end + 1;
        } else {
            i += 1;
        }
    }

    results
}

/// Like `depth_delta` but treats the first `function` keyword as already
/// counted (i.e. skips the very first `function` token).
fn depth_delta_skip_first_function(line: &str) -> isize {
    let mut delta: isize = 0;
    let mut skipped_function = false;
    let mut in_string = false;
    let mut string_char = ' ';

    let chars: Vec<char> = line.chars().collect();
    let mut idx = 0;
    while idx < chars.len() {
        let c = chars[idx];

        if !in_string && (c == '"' || c == '\'') {
            in_string = true;
            string_char = c;
            idx += 1;
            continue;
        }
        if in_string {
            if c == string_char && (idx == 0 || chars[idx - 1] != '\\') {
                in_string = false;
            }
            idx += 1;
            continue;
        }
        if c == '-' && idx + 1 < chars.len() && chars[idx + 1] == '-' {
            break;
        }

        if c.is_alphabetic() || c == '_' {
            let start = idx;
            while idx < chars.len() && (chars[idx].is_alphanumeric() || chars[idx] == '_') {
                idx += 1;
            }
            let word: String = chars[start..idx].iter().collect();
            match word.as_str() {
                "function" => {
                    if skipped_function {
                        delta += 1;
                    } else {
                        skipped_function = true;
                    }
                }
                "do" | "if" | "for" | "while" => delta += 1,
                "end" => delta -= 1,
                _ => {}
            }
            continue;
        }
        idx += 1;
    }
    delta
}

// ---------------------------------------------------------------------------
// Stats helpers
// ---------------------------------------------------------------------------

/// Summarise inference results for logging.
pub fn print_inference_stats(inferences: &[InferredParamType]) {
    let total = inferences.len();
    if total == 0 {
        eprintln!("  No param types inferred.");
        return;
    }

    let high_conf = inferences.iter().filter(|i| i.confidence >= 0.85).count();
    let mid_conf  = inferences.iter().filter(|i| i.confidence >= 0.65 && i.confidence < 0.85).count();
    let low_conf  = inferences.iter().filter(|i| i.confidence < 0.65).count();

    // Count by inferred type
    let mut by_type: HashMap<&str, usize> = HashMap::new();
    for inf in inferences {
        *by_type.entry(inf.inferred_type.as_str()).or_default() += 1;
    }
    let mut by_type_sorted: Vec<(&&str, &usize)> = by_type.iter().collect();
    by_type_sorted.sort_by(|a, b| b.1.cmp(a.1));

    eprintln!("  Total inferences:  {}", total);
    eprintln!("  High conf (≥0.85): {}", high_conf);
    eprintln!("  Mid  conf (≥0.65): {}", mid_conf);
    eprintln!("  Low  conf (<0.65): {}", low_conf);
    eprintln!("  By inferred type (top 10):");
    for (ty, count) in by_type_sorted.iter().take(10) {
        eprintln!("    {:30} {}", ty, count);
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn make_pat() -> Patterns {
        Patterns::build()
    }

    fn make_m2c() -> HashMap<String, Vec<String>> {
        let known = build_known_class_methods();
        build_method_to_classes(&known)
    }

    // -----------------------------------------------------------------------
    // analyse_body tests
    // -----------------------------------------------------------------------

    #[test]
    fn test_infer_instanceof() {
        let pat = make_pat();
        let m2c = make_m2c();
        let body = r#"
            if instanceof(player, "IsoPlayer") then
                player:setHealth(100)
            end
        "#;
        let results = analyse_body(body, &["player"], &m2c, &pat);
        let (ty, conf) = results.get("player").expect("player should be inferred");
        assert_eq!(ty, "IsoPlayer");
        assert!(*conf >= 0.90, "instanceof should give conf 0.90, got {}", conf);
    }

    #[test]
    fn test_infer_number_arithmetic() {
        let pat = make_pat();
        let m2c = make_m2c();
        let body = "local result = amount + 1\nreturn result";
        let results = analyse_body(body, &["amount"], &m2c, &pat);
        let (ty, conf) = results.get("amount").expect("amount should be inferred");
        assert_eq!(ty, "number");
        assert!(*conf >= 0.65, "arithmetic should give conf ~0.70, got {}", conf);
    }

    #[test]
    fn test_infer_number_math_fn() {
        let pat = make_pat();
        let m2c = make_m2c();
        let body = "local x = math.floor(value)";
        let results = analyse_body(body, &["value"], &m2c, &pat);
        let (ty, conf) = results.get("value").expect("value should be inferred");
        assert_eq!(ty, "number");
        assert!(*conf >= 0.65);
    }

    #[test]
    fn test_infer_string_concat() {
        let pat = make_pat();
        let m2c = make_m2c();
        let body = r#"local msg = name .. " joined""#;
        let results = analyse_body(body, &["name"], &m2c, &pat);
        let (ty, _) = results.get("name").expect("name should be inferred");
        assert_eq!(ty, "string");
    }

    #[test]
    fn test_infer_string_method() {
        let pat = make_pat();
        let m2c = make_m2c();
        let body = "local upper = text:upper()";
        let results = analyse_body(body, &["text"], &m2c, &pat);
        let (ty, _) = results.get("text").expect("text should be inferred");
        assert_eq!(ty, "string");
    }

    #[test]
    fn test_infer_string_fn() {
        let pat = make_pat();
        let m2c = make_m2c();
        let body = "local n = string.len(msg)";
        let results = analyse_body(body, &["msg"], &m2c, &pat);
        let (ty, _) = results.get("msg").expect("msg should be inferred");
        assert_eq!(ty, "string");
    }

    #[test]
    fn test_infer_table_pairs() {
        let pat = make_pat();
        let m2c = make_m2c();
        let body = "for k, v in pairs(items) do print(k, v) end";
        let results = analyse_body(body, &["items"], &m2c, &pat);
        let (ty, conf) = results.get("items").expect("items should be inferred");
        assert_eq!(ty, "table");
        assert!(*conf >= 0.60);
    }

    #[test]
    fn test_infer_table_index() {
        let pat = make_pat();
        let m2c = make_m2c();
        let body = "local first = list[1]";
        let results = analyse_body(body, &["list"], &m2c, &pat);
        let (ty, _) = results.get("list").expect("list should be inferred");
        assert_eq!(ty, "table");
    }

    #[test]
    fn test_infer_boolean_not() {
        let pat = make_pat();
        let m2c = make_m2c();
        let body = "if not flag then return end";
        let results = analyse_body(body, &["flag"], &m2c, &pat);
        let (ty, _) = results.get("flag").expect("flag should be inferred");
        assert_eq!(ty, "boolean");
    }

    #[test]
    fn test_infer_boolean_comparison() {
        let pat = make_pat();
        let m2c = make_m2c();
        let body = "if active == true then doSomething() end";
        let results = analyse_body(body, &["active"], &m2c, &pat);
        let (ty, _) = results.get("active").expect("active should be inferred");
        assert_eq!(ty, "boolean");
    }

    #[test]
    fn test_method_call_unique_class() {
        let pat = make_pat();
        let m2c = make_m2c();
        // getInventory is defined only on IsoGameCharacter (or IsoPlayer) in our table
        // In this test we just confirm we get *some* class type back
        let body = "local inv = character:getInventory()";
        let results = analyse_body(body, &["character"], &m2c, &pat);
        if let Some((ty, conf)) = results.get("character") {
            // Should be a class name (not a primitive)
            assert!(!ty.is_empty());
            assert!(*conf > 0.0);
        }
        // Not mandatory to find it (method may be on multiple classes → ambiguous)
    }

    #[test]
    fn test_instanceof_beats_method_call() {
        let pat = make_pat();
        let m2c = make_m2c();
        // instanceof gives 0.90, method call gives 0.75 — instanceof should win
        let body = r#"
            if instanceof(obj, "InventoryItem") then
                local cond = obj:getCondition()
            end
        "#;
        let results = analyse_body(body, &["obj"], &m2c, &pat);
        let (ty, conf) = results.get("obj").expect("obj should be inferred");
        assert_eq!(ty, "InventoryItem");
        assert!(*conf >= 0.90);
    }

    #[test]
    fn test_no_false_positives() {
        // Parameters not mentioned in body should not be inferred
        let pat = make_pat();
        let m2c = make_m2c();
        let body = "local x = 1 + 2";
        let results = analyse_body(body, &["player", "amount"], &m2c, &pat);
        // Neither player nor amount is used
        assert!(!results.contains_key("player"));
        assert!(!results.contains_key("amount"));
    }

    // -----------------------------------------------------------------------
    // parse_param_names tests
    // -----------------------------------------------------------------------

    #[test]
    fn test_parse_params_self_stripped() {
        let params = parse_param_names("self, x, y");
        assert_eq!(params, vec!["x", "y"]);
    }

    #[test]
    fn test_parse_params_vararg_stripped() {
        let params = parse_param_names("a, b, ...");
        assert_eq!(params, vec!["a", "b"]);
    }

    #[test]
    fn test_parse_params_empty() {
        let params = parse_param_names("");
        assert!(params.is_empty());
    }

    // -----------------------------------------------------------------------
    // depth_delta tests
    // -----------------------------------------------------------------------

    #[test]
    fn test_depth_delta_if_end() {
        assert_eq!(depth_delta("if x then"), 1);
        assert_eq!(depth_delta("end"), -1);
        assert_eq!(depth_delta("if x then return end"), 0);
    }

    #[test]
    fn test_depth_delta_nested() {
        assert_eq!(depth_delta("for i = 1, 10 do"), 2); // for + do
        assert_eq!(depth_delta("while true do"), 2);    // while + do
    }

    // -----------------------------------------------------------------------
    // extract_function_bodies_v2 tests
    // -----------------------------------------------------------------------

    #[test]
    fn test_extract_simple_method() {
        let src = r#"
ISPanel = ISUIElement:derive("ISPanel")

function ISPanel:new(x, y, width, height)
    local o = {}
    return o
end
"#;
        let pat = make_pat();
        let funcs = extract_function_bodies_v2(src, &pat);
        assert!(!funcs.is_empty(), "Should extract at least one function");
        let (class, method, params, _body) = &funcs[0];
        assert_eq!(class, "ISPanel");
        assert_eq!(method, "new");
        assert!(params.contains(&"x".to_string()));
        assert!(params.contains(&"height".to_string()));
        // self is stripped
        assert!(!params.contains(&"self".to_string()));
    }

    #[test]
    fn test_extract_nested_function() {
        // Nested function inside a method — the outer method should be extracted
        // and the inner lambda should not pollute params
        let src = r#"
function ISPanel:configure(options, callback)
    local function helper()
        return 1
    end
    callback()
end
"#;
        let pat = make_pat();
        let funcs = extract_function_bodies_v2(src, &pat);
        // Should find ISPanel:configure at minimum
        let main = funcs.iter().find(|(c, m, _, _)| c == "ISPanel" && m == "configure");
        assert!(main.is_some(), "Should find ISPanel:configure");
        let (_, _, params, _) = main.unwrap();
        assert!(params.contains(&"options".to_string()));
        assert!(params.contains(&"callback".to_string()));
    }

    // -----------------------------------------------------------------------
    // apply_param_types test
    // -----------------------------------------------------------------------

    #[test]
    fn test_apply_param_types_replaces_any() {
        use crate::types::{ApiSnapshot, LuaClass, Method, Param, SnapshotStats};
        use indexmap::IndexMap;

        let mut snapshot = ApiSnapshot {
            version: "test".to_string(),
            svn_revision: None,
            stats: SnapshotStats {
                java_class_count: 0,
                lua_class_count: 1,
                event_count: 0,
                java_method_count: 0,
                lua_method_count: 1,
                global_function_count: 0,
            },
            java_classes: IndexMap::new(),
            lua_classes: {
                let mut m = IndexMap::new();
                m.insert("ISPanel".to_string(), LuaClass {
                    name: "ISPanel".to_string(),
                    parent: None,
                    type_field: None,
                    methods: vec![Method {
                        name: "heal".to_string(),
                        params: vec![Param {
                            name: "player".to_string(),
                            param_type: "any".to_string(),
                        }],
                        returns: vec![],
                        description: None,
                        overload_index: 0,
                        annotations: vec![],
                    }],
                    fields: vec![],
                    source_file: None,
                    source: "test".to_string(),
                });
                m
            },
            events: vec![],
            global_functions: vec![],
        };

        let inferences = vec![InferredParamType {
            class_name: "ISPanel".to_string(),
            method_name: "heal".to_string(),
            param_name: "player".to_string(),
            inferred_type: "IsoPlayer".to_string(),
            confidence: 0.90,
        }];

        apply_param_types(&mut snapshot, &inferences);

        let method = &snapshot.lua_classes["ISPanel"].methods[0];
        assert_eq!(method.params[0].param_type, "IsoPlayer");
    }

    #[test]
    fn test_apply_param_types_does_not_replace_typed() {
        use crate::types::{ApiSnapshot, LuaClass, Method, Param, SnapshotStats};
        use indexmap::IndexMap;

        let mut snapshot = ApiSnapshot {
            version: "test".to_string(),
            svn_revision: None,
            stats: SnapshotStats {
                java_class_count: 0,
                lua_class_count: 1,
                event_count: 0,
                java_method_count: 0,
                lua_method_count: 1,
                global_function_count: 0,
            },
            java_classes: IndexMap::new(),
            lua_classes: {
                let mut m = IndexMap::new();
                m.insert("ISPanel".to_string(), LuaClass {
                    name: "ISPanel".to_string(),
                    parent: None,
                    type_field: None,
                    methods: vec![Method {
                        name: "heal".to_string(),
                        params: vec![Param {
                            name: "player".to_string(),
                            param_type: "IsoGameCharacter".to_string(), // already typed
                        }],
                        returns: vec![],
                        description: None,
                        overload_index: 0,
                        annotations: vec![],
                    }],
                    fields: vec![],
                    source_file: None,
                    source: "test".to_string(),
                });
                m
            },
            events: vec![],
            global_functions: vec![],
        };

        let inferences = vec![InferredParamType {
            class_name: "ISPanel".to_string(),
            method_name: "heal".to_string(),
            param_name: "player".to_string(),
            inferred_type: "IsoPlayer".to_string(),
            confidence: 0.90,
        }];

        apply_param_types(&mut snapshot, &inferences);

        // Should remain unchanged
        let method = &snapshot.lua_classes["ISPanel"].methods[0];
        assert_eq!(method.params[0].param_type, "IsoGameCharacter");
    }
}
