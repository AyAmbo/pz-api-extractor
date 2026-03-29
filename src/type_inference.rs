//! Infer return types for Lua methods by analyzing function bodies.
//!
//! Walks PZ game Lua files and, for methods that have no annotated return types,
//! tries to determine what they return by inspecting `return` statements.

use std::path::Path;
use regex::Regex;
use walkdir::WalkDir;

use crate::types::ApiSnapshot;

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

/// Inferred return type(s) for a single method.
#[derive(Debug, Clone)]
pub struct InferredReturn {
    pub class_name: String,
    pub method_name: String,
    /// Deduplicated list of inferred type names.
    pub returns: Vec<String>,
    /// Confidence score 0.0–1.0.
    pub confidence: f32,
}

// ---------------------------------------------------------------------------
// Main entry points
// ---------------------------------------------------------------------------

/// Scan game Lua files under `game_root/media/lua/` and infer return types
/// for every method found.
pub fn infer_return_types(game_root: &Path) -> Vec<InferredReturn> {
    let lua_dir = game_root.join("media").join("lua");
    if !lua_dir.exists() {
        return Vec::new();
    }

    // Pre-compile all regexes once.
    let re_derive = Regex::new(
        r#"^(\w+)\s*=\s*(\w+):derive\s*\(\s*["'](\w+)["']\s*\)"#,
    ).unwrap();
    let re_method = Regex::new(r#"^function\s+(\w+)[:.]([\w_]+)\s*\("#).unwrap();
    let re_return  = Regex::new(r#"\breturn\b(.*)"#).unwrap();

    let mut results: Vec<InferredReturn> = Vec::new();

    for entry in WalkDir::new(&lua_dir)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .filter(|e| e.path().extension().map_or(false, |ext| ext == "lua"))
    {
        let content = match std::fs::read_to_string(entry.path()) {
            Ok(c) => c,
            Err(_) => continue,
        };

        let file_results = process_file(
            &content,
            &re_derive,
            &re_method,
            &re_return,
        );
        results.extend(file_results);
    }

    results
}

/// Apply inferred return types to a snapshot, filling only methods whose
/// `returns` list is empty.
pub fn apply_return_types(snapshot: &mut ApiSnapshot, inferences: &[InferredReturn]) -> usize {
    let mut filled = 0usize;

    // Build a lookup: (class_name, method_name) -> best InferredReturn
    // When there are duplicates keep the highest-confidence one.
    let mut map: std::collections::HashMap<(String, String), &InferredReturn> =
        std::collections::HashMap::new();

    for inf in inferences {
        let key = (inf.class_name.clone(), inf.method_name.clone());
        let entry = map.entry(key).or_insert(inf);
        if inf.confidence > entry.confidence {
            *entry = inf;
        }
    }

    for cls in snapshot.lua_classes.values_mut() {
        for method in cls.methods.iter_mut() {
            if !method.returns.is_empty() {
                continue; // already annotated
            }
            let key = (cls.name.clone(), method.name.clone());
            if let Some(inf) = map.get(&key) {
                if !inf.returns.is_empty() {
                    method.returns = inf.returns.clone();
                    filled += 1;
                }
            }
        }
    }

    filled
}

// ---------------------------------------------------------------------------
// Per-file analysis
// ---------------------------------------------------------------------------

/// Process a single Lua file and return all inferred returns found in it.
fn process_file(
    content: &str,
    re_derive: &Regex,
    re_method: &Regex,
    re_return: &Regex,
) -> Vec<InferredReturn> {
    let lines: Vec<&str> = content.lines().collect();
    let mut results = Vec::new();

    // Track the current class context (set by ClassName = Parent:derive(...))
    let mut current_class: Option<String> = None;

    let mut i = 0;
    while i < lines.len() {
        let trimmed = lines[i].trim();

        // Skip comment lines
        if trimmed.starts_with("--") {
            i += 1;
            continue;
        }

        // Class derivation — update class context
        if let Some(caps) = re_derive.captures(trimmed) {
            current_class = Some(caps[1].to_string());
            i += 1;
            continue;
        }

        // Function definition — extract body until matching `end`
        if let Some(caps) = re_method.captures(trimmed) {
            let class_name = caps[1].to_string();
            let method_name = caps[2].to_string();

            // Use derivation context only if function class == context class.
            // (The regex already gives us the class name from the function line.)
            let owning_class = class_name.clone();

            // Collect function body
            let body_start = i + 1;
            let body_end = find_matching_end(&lines, i);
            let body = &lines[body_start..body_end.min(lines.len())];

            // Update class context from function line (may differ from derive line)
            if current_class.is_none() {
                current_class = Some(owning_class.clone());
            }

            let inferred = infer_from_body(
                body,
                &owning_class,
                &method_name,
                re_return,
            );

            if !inferred.returns.is_empty() {
                results.push(inferred);
            }

            i = body_end + 1;
            continue;
        }

        i += 1;
    }

    results
}

/// Find the line index of the `end` that closes the function beginning on
/// `start_line`.  We do a simple depth-count over block keywords.
fn find_matching_end(lines: &[&str], start_line: usize) -> usize {
    // keywords that open a new block depth
    let re_open = Regex::new(
        r#"\b(function|if|for|while|do|repeat)\b"#,
    ).unwrap();
    let re_close = Regex::new(r#"\b(end|until)\b"#).unwrap();

    let mut depth: i32 = 1; // the `function` on start_line already opened one level

    let mut i = start_line + 1;
    while i < lines.len() {
        let t = lines[i].trim();

        // Skip pure comment lines
        if t.starts_with("--") {
            i += 1;
            continue;
        }

        // Count openers
        for cap in re_open.find_iter(t) {
            // Don't count `function` inside a string literal (rough heuristic: skip
            // if it appears after an odd number of quotes on that line).
            let _ = cap; // we just count all occurrences
            depth += 1;
        }

        // Count closers
        for _cap in re_close.find_iter(t) {
            depth -= 1;
            if depth <= 0 {
                return i;
            }
        }

        i += 1;
    }

    lines.len() // fallback: EOF
}

/// Analyze return statements in a function body and infer types.
fn infer_from_body(
    body: &[&str],
    class_name: &str,
    method_name: &str,
    re_return: &Regex,
) -> InferredReturn {
    let mut types: Vec<String> = Vec::new();
    let mut confidence: f32 = 0.0;

    for line in body {
        let trimmed = line.trim();
        if trimmed.starts_with("--") {
            continue;
        }

        if let Some(caps) = re_return.captures(trimmed) {
            let expr = caps[1].trim().to_string();
            // A bare `return` with nothing after it → no return value
            if expr.is_empty() {
                continue;
            }

            let (inferred, conf) = infer_type_from_expr(&expr, class_name);
            for t in inferred {
                if !types.contains(&t) {
                    types.push(t);
                }
            }
            // Keep the max confidence seen
            if conf > confidence {
                confidence = conf;
            }
        }
    }

    InferredReturn {
        class_name: class_name.to_string(),
        method_name: method_name.to_string(),
        returns: types,
        confidence,
    }
}

/// Given a return expression string, return (inferred_types, confidence).
fn infer_type_from_expr(expr: &str, class_name: &str) -> (Vec<String>, f32) {
    let expr = expr.trim();

    // Multiple returns: `return x, y`
    if expr.contains(',') {
        let parts: Vec<&str> = expr.splitn(2, ',').collect();
        let (mut t1, c1) = infer_type_from_expr(parts[0].trim(), class_name);
        let (t2, c2) = infer_type_from_expr(parts[1].trim(), class_name);
        for t in t2 {
            if !t1.contains(&t) { t1.push(t); }
        }
        return (t1, c1.max(c2));
    }

    // Strip trailing comment
    let expr = if let Some(pos) = expr.find("--") {
        expr[..pos].trim()
    } else {
        expr
    };

    // Boolean literals
    if expr == "true" || expr == "false" {
        return (vec!["boolean".to_string()], 1.0);
    }

    // nil
    if expr == "nil" {
        return (vec!["nil".to_string()], 1.0);
    }

    // Numeric literal: optional sign, digits, optional decimal
    {
        let re_num = Regex::new(r#"^-?\d+(\.\d+)?$"#).unwrap();
        if re_num.is_match(expr) {
            return (vec!["number".to_string()], 1.0);
        }
    }

    // String literal (double or single quotes)
    if (expr.starts_with('"') && expr.ends_with('"'))
        || (expr.starts_with('\'') && expr.ends_with('\''))
    {
        return (vec!["string".to_string()], 1.0);
    }

    // Empty table: `{}`
    if expr == "{}" {
        return (vec!["table".to_string()], 1.0);
    }

    // `return self` → the owning class type
    if expr == "self" {
        return (vec![class_name.to_string()], 0.9);
    }

    // `return self.fieldName` → unknown field type (heuristic)
    {
        let re_self_field = Regex::new(r#"^self\.(\w+)$"#).unwrap();
        if let Some(_caps) = re_self_field.captures(expr) {
            // We don't have field type info here; emit the class as a fallback
            return (vec![class_name.to_string()], 0.5);
        }
    }

    // Constructor call: `return SomeClass:new(...)` or `return SomeClass.new(...)`
    {
        let re_new = Regex::new(r#"^(\w+)[.:]new\s*\("#).unwrap();
        if let Some(caps) = re_new.captures(expr) {
            return (vec![caps[1].to_string()], 0.95);
        }
    }

    // `return CGlobalObjectSystem.new(self, ...)` — same class style
    {
        let re_new2 = Regex::new(r#"^(\w+)\.new\s*\("#).unwrap();
        if let Some(caps) = re_new2.captures(expr) {
            return (vec![caps[1].to_string()], 0.9);
        }
    }

    // `return someVar:getXxx(...)` — getter pattern, return value likely a specific type
    {
        let re_getter = Regex::new(r#"^\w+:get(\w+)\s*\("#).unwrap();
        if re_getter.is_match(expr) {
            // We know it returns something but not what — low confidence
            return (vec!["any".to_string()], 0.3);
        }
    }

    // `return instanceof(...)` — boolean test
    if expr.starts_with("instanceof(") {
        return (vec!["boolean".to_string()], 0.9);
    }

    // `return #something` — table length → number
    if expr.starts_with('#') {
        return (vec!["number".to_string()], 0.9);
    }

    // Arithmetic expressions that look numeric
    {
        let re_arith = Regex::new(r#"^[\w.]+\s*[+\-*/%]\s*[\w.]+$"#).unwrap();
        if re_arith.is_match(expr) {
            return (vec!["number".to_string()], 0.6);
        }
    }

    // Not enough info
    (Vec::new(), 0.0)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn run_infer(lua: &str) -> Vec<InferredReturn> {
        let re_derive = Regex::new(
            r#"^(\w+)\s*=\s*(\w+):derive\s*\(\s*["'](\w+)["']\s*\)"#,
        ).unwrap();
        let re_method = Regex::new(r#"^function\s+(\w+)[:.]([\w_]+)\s*\("#).unwrap();
        let re_return  = Regex::new(r#"\breturn\b(.*)"#).unwrap();
        process_file(lua, &re_derive, &re_method, &re_return)
    }

    // ------------------------------------------------------------------
    // Test 1: simple literal returns
    // ------------------------------------------------------------------
    #[test]
    fn test_simple_literal_returns() {
        let lua = r#"
MyClass = ISBase:derive("MyClass")

function MyClass:getBool()
    return true
end

function MyClass:getNum()
    return 42
end

function MyClass:getNegNum()
    return -1
end

function MyClass:getStr()
    return "hello"
end

function MyClass:getNil()
    return nil
end

function MyClass:getTable()
    return {}
end
"#;
        let results = run_infer(lua);

        let find = |name: &str| -> Vec<String> {
            results.iter()
                .find(|r| r.method_name == name)
                .map(|r| r.returns.clone())
                .unwrap_or_default()
        };

        assert_eq!(find("getBool"), vec!["boolean"]);
        assert_eq!(find("getNum"),  vec!["number"]);
        assert_eq!(find("getNegNum"), vec!["number"]);
        assert_eq!(find("getStr"),  vec!["string"]);
        assert_eq!(find("getNil"),  vec!["nil"]);
        assert_eq!(find("getTable"), vec!["table"]);
    }

    // ------------------------------------------------------------------
    // Test 2: `return self` infers the class type
    // ------------------------------------------------------------------
    #[test]
    fn test_self_return() {
        let lua = r#"
MyWidget = ISPanel:derive("MyWidget")

function MyWidget:setColor(r, g, b)
    self.r = r
    self.g = g
    self.b = b
    return self
end
"#;
        let results = run_infer(lua);
        let r = results.iter().find(|r| r.method_name == "setColor").unwrap();
        assert_eq!(r.returns, vec!["MyWidget"]);
        assert!(r.confidence >= 0.8);
    }

    // ------------------------------------------------------------------
    // Test 3: constructor returns
    // ------------------------------------------------------------------
    #[test]
    fn test_constructor_return() {
        let lua = r#"
CCampfireGlobalObject = CGlobalObject:derive("CCampfireGlobalObject")

function CCampfireGlobalObject:new(luaSystem, globalObject)
    local o = CGlobalObject.new(self, luaSystem, globalObject)
    return o
end

function CCampfireSystem:newLuaObject(globalObject)
    return CCampfireGlobalObject:new(self, globalObject)
end
"#;
        let results = run_infer(lua);

        // The `newLuaObject` method returns a constructor call
        let r = results.iter().find(|r| r.method_name == "newLuaObject").unwrap();
        assert_eq!(r.returns, vec!["CCampfireGlobalObject"]);
        assert!(r.confidence >= 0.9);
    }

    // ------------------------------------------------------------------
    // Test 4: multiple return values
    // ------------------------------------------------------------------
    #[test]
    fn test_multiple_returns() {
        let lua = r#"
SomeClass = ISBase:derive("SomeClass")

function SomeClass:getCoords()
    return 10, 20
end
"#;
        let results = run_infer(lua);
        let r = results.iter().find(|r| r.method_name == "getCoords").unwrap();
        // Both values are numbers
        assert_eq!(r.returns, vec!["number"]);
    }

    // ------------------------------------------------------------------
    // Test 5: apply_return_types fills empty returns in snapshot
    // ------------------------------------------------------------------
    #[test]
    fn test_apply_return_types() {
        use indexmap::IndexMap;
        use crate::types::{ApiSnapshot, LuaClass, Method, SnapshotStats};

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
                m.insert("MyClass".to_string(), LuaClass {
                    name: "MyClass".to_string(),
                    parent: None,
                    type_field: None,
                    methods: vec![
                        Method {
                            name: "getFlag".to_string(),
                            params: vec![],
                            returns: vec![], // empty — to be filled
                            description: None,
                            overload_index: 0,
                            annotations: vec![],
                        },
                        Method {
                            name: "getKnown".to_string(),
                            params: vec![],
                            returns: vec!["boolean".to_string()], // already filled
                            description: None,
                            overload_index: 0,
                            annotations: vec![],
                        },
                    ],
                    fields: vec![],
                    source_file: None,
                    source: "test".to_string(),
                });
                m
            },
            events: vec![],
            global_functions: vec![],
        };

        let inferences = vec![
            InferredReturn {
                class_name: "MyClass".to_string(),
                method_name: "getFlag".to_string(),
                returns: vec!["boolean".to_string()],
                confidence: 1.0,
            },
        ];

        let filled = apply_return_types(&mut snapshot, &inferences);
        assert_eq!(filled, 1);

        let cls = &snapshot.lua_classes["MyClass"];
        let m = cls.methods.iter().find(|m| m.name == "getFlag").unwrap();
        assert_eq!(m.returns, vec!["boolean"]);

        // Pre-filled method must not be overwritten
        let m2 = cls.methods.iter().find(|m| m.name == "getKnown").unwrap();
        assert_eq!(m2.returns, vec!["boolean"]);
    }
}
