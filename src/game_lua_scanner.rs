//! Scan PZ game's media/lua/ directory to extract API surface from actual game code.
//!
//! Extracts:
//! - Class derivations (ISBaseObject:derive)
//! - Function definitions
//! - Global variables and tables
//! - require() dependencies
//! - Event hooks (Events.OnXxx.Add)

use std::path::Path;
use anyhow::Result;
use indexmap::IndexMap;
use regex::Regex;
use walkdir::WalkDir;

use crate::types::*;

pub struct GameLuaData {
    pub lua_classes: IndexMap<String, LuaClass>,
    pub global_functions: Vec<GlobalFunction>,
    pub require_graph: Vec<(String, String)>, // (file, required_module)
    pub event_hooks: Vec<EventHook>,
}

#[allow(dead_code)]
pub struct EventHook {
    pub event_name: String,
    pub callback_name: String,
    pub source_file: String,
    pub line: u32,
}

/// Scan all Lua files in a PZ game directory.
pub fn scan_game_lua(game_root: &Path) -> Result<GameLuaData> {
    let lua_dir = game_root.join("media").join("lua");

    let mut data = GameLuaData {
        lua_classes: IndexMap::new(),
        global_functions: Vec::new(),
        require_graph: Vec::new(),
        event_hooks: Vec::new(),
    };

    if !lua_dir.exists() {
        return Ok(data);
    }

    let re_derive = Regex::new(r#"^(\w+)\s*=\s*(\w+):derive\s*\(\s*["'](\w+)["']\s*\)"#).unwrap();
    let re_func_method = Regex::new(r#"^function\s+(\w+):(\w+)\s*\(([^)]*)\)"#).unwrap();
    let re_func_static = Regex::new(r#"^function\s+(\w+)\.(\w+)\s*\(([^)]*)\)"#).unwrap();
    let re_func_global = Regex::new(r#"^function\s+(\w+)\s*\(([^)]*)\)"#).unwrap();
    let re_require = Regex::new(r#"require\s*[("]\s*["']([^"']+)["']"#).unwrap();
    let re_event_add = Regex::new(r#"Events\.(\w+)\.Add\s*\(\s*(\w+)"#).unwrap();
    let re_type_field = Regex::new(r#"^(\w+)\.Type\s*=\s*["'](\w+)["']"#).unwrap();
    let re_global_table = Regex::new(r#"^(\w+)\s*=\s*(\w+\s*and\s*\w+\s*or\s*)?\s*\{\s*\}"#).unwrap();
    let re_param_ann = Regex::new(r#"^---@param\s+(\w+)\s+(\S+)"#).unwrap();
    let re_return_ann = Regex::new(r#"^---@return\s+(\S+)"#).unwrap();

    for entry in WalkDir::new(&lua_dir)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .filter(|e| e.path().extension().map_or(false, |ext| ext == "lua"))
    {
        let path = entry.path();
        let content = match std::fs::read_to_string(path) {
            Ok(c) => c,
            Err(_) => continue,
        };
        let rel_path = path.strip_prefix(game_root).unwrap_or(path);
        let rel_str = rel_path.to_string_lossy().to_string();

        // Track which classes we find in this file
        let mut file_classes: IndexMap<String, (Option<String>, Option<String>, Vec<Method>)> = IndexMap::new();

        let mut pending_params: Vec<Param> = Vec::new();
        let mut pending_returns: Vec<String> = Vec::new();

        for (line_num, line) in content.lines().enumerate() {
            let trimmed = line.trim();

            // Handle EmmyLua annotation lines before general comment skip
            if trimmed.starts_with("---@param") {
                if let Some(caps) = re_param_ann.captures(trimmed) {
                    pending_params.push(Param {
                        name: caps[1].to_string(),
                        param_type: caps[2].to_string(),
                    });
                }
                continue;
            }
            if trimmed.starts_with("---@return") {
                if let Some(caps) = re_return_ann.captures(trimmed) {
                    pending_returns.push(caps[1].to_string());
                }
                continue;
            }

            // Skip comments
            if trimmed.starts_with("--") {
                continue;
            }

            // Class derivation: ISPanel = ISUIElement:derive("ISPanel")
            if let Some(caps) = re_derive.captures(trimmed) {
                let class_name = caps[1].to_string();
                let parent = caps[2].to_string();
                let type_val = caps[3].to_string();
                file_classes.entry(class_name)
                    .or_insert_with(|| (Some(parent), Some(type_val), Vec::new()));
                pending_params.clear();
                pending_returns.clear();
                continue;
            }

            // Global table init: MyClass = MyClass or {}
            // or: MyClass = {}
            if let Some(caps) = re_global_table.captures(trimmed) {
                let name = caps[1].to_string();
                // Only track if it looks like a class name (PascalCase)
                if name.chars().next().map_or(false, |c| c.is_uppercase()) {
                    file_classes.entry(name)
                        .or_insert_with(|| (None, None, Vec::new()));
                }
                pending_params.clear();
                pending_returns.clear();
                continue;
            }

            // Type field: ISPanel.Type = "ISPanel"
            if let Some(caps) = re_type_field.captures(trimmed) {
                let class_name = caps[1].to_string();
                let type_val = caps[2].to_string();
                if let Some(entry) = file_classes.get_mut(&class_name) {
                    entry.1 = Some(type_val);
                }
                pending_params.clear();
                pending_returns.clear();
                continue;
            }

            // Method: function ClassName:methodName(...)
            if let Some(caps) = re_func_method.captures(trimmed) {
                let class_name = caps[1].to_string();
                let method_name = caps[2].to_string();
                let params_str = &caps[3];
                let params = if !pending_params.is_empty() {
                    std::mem::take(&mut pending_params)
                } else {
                    parse_params(params_str)
                };
                let returns = std::mem::take(&mut pending_returns);

                let entry = file_classes.entry(class_name)
                    .or_insert_with(|| (None, None, Vec::new()));
                entry.2.push(Method {
                    name: method_name,
                    params,
                    returns,
                    description: None,
                    overload_index: 0,
                    annotations: Vec::new(),
                });
                continue;
            }

            // Static method: function ClassName.methodName(...)
            if let Some(caps) = re_func_static.captures(trimmed) {
                let class_name = caps[1].to_string();
                let method_name = caps[2].to_string();
                let params_str = &caps[3];
                let params = if !pending_params.is_empty() {
                    std::mem::take(&mut pending_params)
                } else {
                    parse_params(params_str)
                };
                let returns = std::mem::take(&mut pending_returns);

                // Only if class_name looks like a class
                if class_name.chars().next().map_or(false, |c| c.is_uppercase()) {
                    let entry = file_classes.entry(class_name)
                        .or_insert_with(|| (None, None, Vec::new()));
                    entry.2.push(Method {
                        name: method_name,
                        params,
                        returns,
                        description: None,
                        overload_index: 0,
                        annotations: vec!["static".to_string()],
                    });
                } else {
                    pending_params.clear();
                    pending_returns.clear();
                }
                continue;
            }

            // Global function: function myFunc(...)
            if let Some(caps) = re_func_global.captures(trimmed) {
                let func_name = caps[1].to_string();
                let params_str = &caps[2];

                // Skip local functions (checked by the regex already excluding "local")
                if !trimmed.starts_with("local ") {
                    let params = if !pending_params.is_empty() {
                        std::mem::take(&mut pending_params)
                    } else {
                        parse_params(params_str)
                    };
                    let returns = std::mem::take(&mut pending_returns);
                    data.global_functions.push(GlobalFunction {
                        name: func_name,
                        params,
                        returns,
                        description: None,
                        source: rel_str.clone(),
                    });
                } else {
                    pending_params.clear();
                    pending_returns.clear();
                }
                continue;
            }

            // Non-function, non-annotation line — clear any pending annotation state
            pending_params.clear();
            pending_returns.clear();

            // require
            for caps in re_require.captures_iter(trimmed) {
                data.require_graph.push((rel_str.clone(), caps[1].to_string()));
            }

            // Event hooks
            if let Some(caps) = re_event_add.captures(trimmed) {
                data.event_hooks.push(EventHook {
                    event_name: caps[1].to_string(),
                    callback_name: caps[2].to_string(),
                    source_file: rel_str.clone(),
                    line: (line_num + 1) as u32,
                });
            }
        }

        // Save classes from this file
        for (name, (parent, type_field, methods)) in file_classes {
            data.lua_classes.entry(name.clone())
                .and_modify(|existing| {
                    // Merge methods from multiple files
                    for m in &methods {
                        if !existing.methods.iter().any(|em| em.name == m.name) {
                            existing.methods.push(m.clone());
                        }
                    }
                    if parent.is_some() && existing.parent.is_none() {
                        existing.parent = parent.clone();
                    }
                })
                .or_insert_with(|| LuaClass {
                    name: name.clone(),
                    parent,
                    type_field,
                    methods,
                    fields: Vec::new(),
                    source_file: Some(rel_str.clone()),
                    source: "game_lua".to_string(),
                });
        }
    }

    Ok(data)
}

fn parse_params(params_str: &str) -> Vec<Param> {
    params_str
        .split(',')
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .map(|p| Param {
            name: p.to_string(),
            param_type: "any".to_string(), // Lua is dynamically typed
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn test_scan_game_lua() {
        let dir = tempfile::tempdir().unwrap();
        let lua_dir = dir.path().join("media").join("lua").join("client").join("ISUI");
        std::fs::create_dir_all(&lua_dir).unwrap();

        let mut f = std::fs::File::create(lua_dir.join("ISPanel.lua")).unwrap();
        writeln!(f, r#"ISPanel = ISUIElement:derive("ISPanel")"#).unwrap();
        writeln!(f, r#"ISPanel.Type = "ISPanel""#).unwrap();
        writeln!(f, "").unwrap();
        writeln!(f, "function ISPanel:initialise()").unwrap();
        writeln!(f, "end").unwrap();
        writeln!(f, "").unwrap();
        writeln!(f, "function ISPanel:new(x, y, width, height)").unwrap();
        writeln!(f, "  local o = {{}}").unwrap();
        writeln!(f, "  return o").unwrap();
        writeln!(f, "end").unwrap();

        let data = scan_game_lua(dir.path()).unwrap();
        assert!(data.lua_classes.contains_key("ISPanel"));
        let cls = &data.lua_classes["ISPanel"];
        assert_eq!(cls.parent.as_deref(), Some("ISUIElement"));
        assert_eq!(cls.type_field.as_deref(), Some("ISPanel"));
        assert!(cls.methods.iter().any(|m| m.name == "initialise"));
        assert!(cls.methods.iter().any(|m| m.name == "new"));
    }

    #[test]
    fn test_game_lua_annotations() {
        let dir = tempfile::tempdir().unwrap();
        let lua_dir = dir.path().join("media").join("lua").join("client");
        std::fs::create_dir_all(&lua_dir).unwrap();

        let mut f = std::fs::File::create(lua_dir.join("test.lua")).unwrap();
        writeln!(f, "---@param player IsoPlayer").unwrap();
        writeln!(f, "---@param amount number").unwrap();
        writeln!(f, "---@return boolean").unwrap();
        writeln!(f, "function MyMod.heal(player, amount)").unwrap();
        writeln!(f, "  return true").unwrap();
        writeln!(f, "end").unwrap();

        let data = scan_game_lua(dir.path()).unwrap();
        let cls = data.lua_classes.get("MyMod").expect("MyMod should exist");
        let method = cls.methods.iter().find(|m| m.name == "heal").expect("heal should exist");
        assert_eq!(method.params.len(), 2);
        assert_eq!(method.params[0].param_type, "IsoPlayer");
        assert_eq!(method.params[1].param_type, "number");
        assert_eq!(method.returns, vec!["boolean"]);
    }

    #[test]
    fn test_event_hooks() {
        let dir = tempfile::tempdir().unwrap();
        let lua_dir = dir.path().join("media").join("lua").join("client");
        std::fs::create_dir_all(&lua_dir).unwrap();

        let mut f = std::fs::File::create(lua_dir.join("test.lua")).unwrap();
        writeln!(f, "local function onPlayerDeath(player)").unwrap();
        writeln!(f, "  print('died')").unwrap();
        writeln!(f, "end").unwrap();
        writeln!(f, "Events.OnPlayerDeath.Add(onPlayerDeath)").unwrap();

        let data = scan_game_lua(dir.path()).unwrap();
        assert_eq!(data.event_hooks.len(), 1);
        assert_eq!(data.event_hooks[0].event_name, "OnPlayerDeath");
        assert_eq!(data.event_hooks[0].callback_name, "onPlayerDeath");
    }
}
