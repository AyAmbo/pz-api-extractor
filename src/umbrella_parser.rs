//! Parse Umbrella EmmyLua/LuaCATS type stubs into structured API data.
//!
//! Handles annotations:
//! - `---@class ClassName : Parent, Interface1, Interface2`
//! - `---@field fieldName Type Description`
//! - `---@param paramName Type`
//! - `---@return Type`
//! - `---@alias AliasName fun(p1:T1,p2:T2)`
//! - `---@deprecated`

use std::path::Path;
use anyhow::Result;
use indexmap::IndexMap;
use regex::Regex;
use walkdir::WalkDir;

use crate::types::*;

/// Parse all Umbrella stubs under a root directory.
/// Supports both B42 format (java/, lua/, events.lua) and B41 format (Candle/, Lua/, Events/).
pub fn parse_umbrella(umbrella_root: &Path) -> Result<UmbrellaData> {
    // B42 paths
    let java_dir = umbrella_root.join("java");
    let lua_dir = umbrella_root.join("lua");
    let events_file = umbrella_root.join("events.lua");
    // B41 paths (Candle = Java stubs, Lua = Lua stubs, Events = event definitions)
    let candle_dir = umbrella_root.join("Candle");
    let lua_dir_b41 = umbrella_root.join("Lua");
    let events_dir_b41 = umbrella_root.join("Events");

    let mut data = UmbrellaData {
        java_classes: IndexMap::new(),
        lua_classes: IndexMap::new(),
        events: Vec::new(),
        global_functions: Vec::new(),
    };

    // Parse Java-exposed classes (B42: java/, B41: Candle/)
    if java_dir.exists() {
        parse_directory(&java_dir, &mut data, ClassKind::Java)?;
    }
    if candle_dir.exists() {
        parse_directory(&candle_dir, &mut data, ClassKind::Java)?;
    }

    // Parse Lua-side classes (B42: lua/, B41: Lua/)
    if lua_dir.exists() {
        parse_directory(&lua_dir, &mut data, ClassKind::Lua)?;
    }
    if lua_dir_b41.exists() {
        parse_directory(&lua_dir_b41, &mut data, ClassKind::Lua)?;
    }

    // Parse events (B42: events.lua, B41: Events/Events.lua)
    if events_file.exists() {
        let content = std::fs::read_to_string(&events_file)?;
        data.events = parse_events(&content);
    } else if events_dir_b41.exists() {
        let b41_events = events_dir_b41.join("Events.lua");
        if b41_events.exists() {
            let content = std::fs::read_to_string(&b41_events)?;
            data.events = parse_events(&content);
        }
    }

    Ok(data)
}

pub struct UmbrellaData {
    pub java_classes: IndexMap<String, JavaClass>,
    pub lua_classes: IndexMap<String, LuaClass>,
    pub events: Vec<Event>,
    pub global_functions: Vec<GlobalFunction>,
}

#[derive(Clone, Copy)]
enum ClassKind {
    Java,
    Lua,
}

fn parse_directory(dir: &Path, data: &mut UmbrellaData, kind: ClassKind) -> Result<()> {
    for entry in WalkDir::new(dir)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .filter(|e| e.path().extension().map_or(false, |ext| ext == "lua"))
    {
        let content = match std::fs::read_to_string(entry.path()) {
            Ok(c) => c,
            Err(_) => continue,
        };
        let rel_path = entry.path().strip_prefix(dir).unwrap_or(entry.path());
        let rel_str = rel_path.to_string_lossy().to_string();

        match kind {
            ClassKind::Java => parse_java_stub(&content, &rel_str, data),
            ClassKind::Lua => parse_lua_stub(&content, &rel_str, data),
        }
    }
    Ok(())
}

/// Parse a Java-exposed class stub file.
fn parse_java_stub(content: &str, source_file: &str, data: &mut UmbrellaData) {
    let lines: Vec<&str> = content.lines().collect();
    let mut i = 0;

    // Regex patterns — handle both `---@tag` (B42) and `--- @tag` (B41) formats
    let re_class = Regex::new(r"^---\s*@class\s+([\w.]+)(?:\s*:\s*(.+))?").unwrap();
    let re_field = Regex::new(r"^---\s*@field\s+(?:public\s+)?(\w+)\s+(\S+)(?:\s+(.*))?").unwrap();
    let re_param = Regex::new(r"^---\s*@param\s+(\w+)\s+(\S+)").unwrap();
    let re_return = Regex::new(r"^---\s*@return\s+(\S+)").unwrap();
    let re_deprecated = Regex::new(r"^---\s*@deprecated").unwrap();
    // Match both B42: function __ClassName:method() and B41: function ClassName.method()
    let re_func = Regex::new(r"^function\s+_?_?([\w.]+)[:.:](\w+)\s*\(([^)]*)\)").unwrap();
    let re_local_var = Regex::new(r"^local\s+_?_?([\w.]+)\s*=\s*\{\}").unwrap();
    // B41: ClassName = {};
    let re_class_init = Regex::new(r"^([\w.]+)\s*=\s*\{\s*\};?\s*$").unwrap();

    let mut current_class: Option<String> = None;
    let mut current_fields: Vec<Field> = Vec::new();
    let mut current_methods: Vec<Method> = Vec::new();
    let mut current_parent: Option<String> = None;
    let mut current_interfaces: Vec<String> = Vec::new();
    let mut pending_params: Vec<Param> = Vec::new();
    let mut pending_returns: Vec<String> = Vec::new();
    let mut pending_desc: Option<String> = None;
    let mut pending_deprecated = false;
    let mut overload_counts: IndexMap<String, u32> = IndexMap::new();

    while i < lines.len() {
        let line = lines[i].trim();

        // Skip meta marker
        if line.starts_with("---@meta") || line.starts_with("--- @meta") {
            i += 1;
            continue;
        }

        // Class declaration
        if let Some(caps) = re_class.captures(line) {
            // Save previous class
            if let Some(ref class_name) = current_class {
                save_java_class(data, class_name, &current_parent, &current_interfaces,
                    &current_methods, &current_fields, source_file);
            }

            let class_name = caps[1].to_string();
            current_parent = None;
            current_interfaces = Vec::new();

            if let Some(parents_str) = caps.get(2) {
                let parts: Vec<&str> = parents_str.as_str().split(',').map(|s| s.trim()).collect();
                if let Some(first) = parts.first() {
                    current_parent = Some(first.to_string());
                }
                for p in parts.iter().skip(1) {
                    current_interfaces.push(p.to_string());
                }
            }

            current_class = Some(class_name);
            current_fields = Vec::new();
            current_methods = Vec::new();
            overload_counts = IndexMap::new();
            i += 1;
            continue;
        }

        // Local var declaration (starts the class body) — B42: local __IsoPlayer = {}
        if re_local_var.is_match(line) {
            i += 1;
            continue;
        }

        // B41 class init: IsoPlayer = {};
        if let Some(caps) = re_class_init.captures(line) {
            // Only if it matches current class name (don't create new classes from this)
            let name = &caps[1];
            if current_class.as_deref() == Some(name) {
                i += 1;
                continue;
            }
        }

        // Field
        if let Some(caps) = re_field.captures(line) {
            current_fields.push(Field {
                name: caps[1].to_string(),
                field_type: caps[2].to_string(),
                description: caps.get(3).map(|m| m.as_str().to_string()),
            });
            i += 1;
            continue;
        }

        // B41: ---@implement Interface
        if line.starts_with("--- @implement") || line.starts_with("---@implement") {
            let iface = line.split_whitespace().last().unwrap_or("").to_string();
            if !iface.is_empty() && !iface.starts_with("@") {
                current_interfaces.push(iface);
            }
            i += 1;
            continue;
        }

        // Skip B41 annotations we don't need: @public, @static, @protected, @private
        if line.starts_with("--- @public") || line.starts_with("--- @static") ||
           line.starts_with("--- @protected") || line.starts_with("--- @private") {
            i += 1;
            continue;
        }

        // Param annotation (accumulate for next function)
        if let Some(caps) = re_param.captures(line) {
            pending_params.push(Param {
                name: caps[1].to_string(),
                param_type: caps[2].to_string(),
            });
            i += 1;
            continue;
        }

        // Return annotation
        if let Some(caps) = re_return.captures(line) {
            pending_returns.push(caps[1].to_string());
            i += 1;
            continue;
        }

        // Deprecated annotation
        if re_deprecated.is_match(line) {
            pending_deprecated = true;
            i += 1;
            continue;
        }

        // Description comment (not an annotation)
        if line.starts_with("---") && !line.starts_with("---@") {
            let desc = line.trim_start_matches('-').trim();
            if !desc.is_empty() {
                pending_desc = Some(desc.to_string());
            }
            i += 1;
            continue;
        }

        // Function definition
        if let Some(caps) = re_func.captures(line) {
            let method_name = caps[2].to_string();
            let count = overload_counts.entry(method_name.clone()).or_insert(0);
            *count += 1;

            let mut annotations = Vec::new();
            if pending_deprecated {
                annotations.push("deprecated".to_string());
            }

            current_methods.push(Method {
                name: method_name,
                params: std::mem::take(&mut pending_params),
                returns: std::mem::take(&mut pending_returns),
                description: pending_desc.take(),
                overload_index: *count - 1,
                annotations,
            });
            pending_deprecated = false;
            i += 1;
            continue;
        }

        // Clear pending state on non-annotation non-function lines
        if !line.is_empty() && !line.starts_with("--") {
            pending_params.clear();
            pending_returns.clear();
            pending_desc = None;
            pending_deprecated = false;
        }

        i += 1;
    }

    // Save final class
    if let Some(ref class_name) = current_class {
        save_java_class(data, class_name, &current_parent, &current_interfaces,
            &current_methods, &current_fields, source_file);
    }
}

fn save_java_class(
    data: &mut UmbrellaData,
    class_name: &str,
    parent: &Option<String>,
    interfaces: &[String],
    methods: &[Method],
    fields: &[Field],
    source_file: &str,
) {
    // Derive qualified name from source file path
    // e.g. "zombie/iso/IsoPlayer.lua" -> "zombie.iso.IsoPlayer"
    // For __package.lua files, use the directory as the package
    let qualified = if source_file.ends_with("__package.lua") {
        let pkg = source_file
            .trim_end_matches("/__package.lua")
            .trim_end_matches("\\__package.lua")
            .replace('/', ".")
            .replace('\\', ".");
        format!("{}.{}", pkg, class_name)
    } else {
        source_file
            .trim_end_matches(".lua")
            .replace('/', ".")
            .replace('\\', ".")
    };

    // Check for "(Not exposed)" marker - skip these
    // Actually, we want to include them but mark as not exposed

    data.java_classes.insert(class_name.to_string(), JavaClass {
        qualified_name: qualified,
        simple_name: class_name.to_string(),
        parent: parent.clone(),
        interfaces: interfaces.to_vec(),
        methods: methods.to_vec(),
        fields: fields.to_vec(),
        lua_exposed: true,
        source: "umbrella".to_string(),
    });
}

/// Parse a Lua-side class stub file (ISPanel, ISButton etc).
fn parse_lua_stub(content: &str, source_file: &str, data: &mut UmbrellaData) {
    let lines: Vec<&str> = content.lines().collect();

    let re_class = Regex::new(r"^---@class\s+([\w.]+)(?:\s*:\s*(.+))?").unwrap();
    // Match both: ---@field name Type  AND  ---@field public name Type (B41 Candle format)
    let re_field = Regex::new(r"^---@field\s+(?:public\s+)?(\w+)\s+(\S+)(?:\s+(.*))?").unwrap();
    let re_param = Regex::new(r"^---@param\s+(\w+)\s+(\S+)").unwrap();
    let re_return = Regex::new(r"^---@return\s+(\S+)").unwrap();
    let re_func = Regex::new(r"^function\s+(\w+):(\w+)\s*\(([^)]*)\)").unwrap();
    let re_derive = Regex::new(r"^(\w+)\s*=\s*(\w+):derive\s*\(").unwrap();
    let re_type = Regex::new(r#"^(\w+)\.Type\s*=\s*"(\w+)""#).unwrap();

    let mut current_class: Option<String> = None;
    let mut current_parent: Option<String> = None;
    let mut current_type: Option<String> = None;
    let mut current_fields: Vec<Field> = Vec::new();
    let mut current_methods: Vec<Method> = Vec::new();
    let mut pending_params: Vec<Param> = Vec::new();
    let mut pending_returns: Vec<String> = Vec::new();
    let mut pending_desc: Option<String> = None;

    for line in &lines {
        let trimmed = line.trim();

        if trimmed.starts_with("---@meta") || trimmed.starts_with("--- @meta") {
            continue;
        }

        // Class annotation
        if let Some(caps) = re_class.captures(trimmed) {
            // Save previous class
            if let Some(ref name) = current_class {
                save_lua_class(data, name, &current_parent, &current_type,
                    &current_methods, &current_fields, source_file);
            }

            current_class = Some(caps[1].to_string());
            current_parent = caps.get(2).map(|m| {
                m.as_str().split(',').next().unwrap_or("").trim().to_string()
            });
            current_type = None;
            current_fields = Vec::new();
            current_methods = Vec::new();
            continue;
        }

        // Derive pattern
        if let Some(caps) = re_derive.captures(trimmed) {
            if current_class.is_none() {
                current_class = Some(caps[1].to_string());
                current_parent = Some(caps[2].to_string());
            }
            continue;
        }

        // Type field
        if let Some(caps) = re_type.captures(trimmed) {
            if current_class.as_deref() == Some(&caps[1]) {
                current_type = Some(caps[2].to_string());
            }
            continue;
        }

        // Field
        if let Some(caps) = re_field.captures(trimmed) {
            current_fields.push(Field {
                name: caps[1].to_string(),
                field_type: caps[2].to_string(),
                description: caps.get(3).map(|m| m.as_str().to_string()),
            });
            continue;
        }

        // Param
        if let Some(caps) = re_param.captures(trimmed) {
            pending_params.push(Param {
                name: caps[1].to_string(),
                param_type: caps[2].to_string(),
            });
            continue;
        }

        // Return
        if let Some(caps) = re_return.captures(trimmed) {
            pending_returns.push(caps[1].to_string());
            continue;
        }

        // Description
        if trimmed.starts_with("---") && !trimmed.starts_with("---@") {
            let desc = trimmed.trim_start_matches('-').trim();
            if !desc.is_empty() {
                pending_desc = Some(desc.to_string());
            }
            continue;
        }

        // Function
        if let Some(caps) = re_func.captures(trimmed) {
            let class_name = &caps[1];
            let method_name = caps[2].to_string();

            // Only add if it belongs to current class
            if current_class.as_deref() == Some(class_name) {
                current_methods.push(Method {
                    name: method_name,
                    params: std::mem::take(&mut pending_params),
                    returns: std::mem::take(&mut pending_returns),
                    description: pending_desc.take(),
                    overload_index: 0,
                    annotations: Vec::new(),
                });
            }
            continue;
        }

        // Clear pending on non-annotation lines
        if !trimmed.is_empty() && !trimmed.starts_with("--") {
            pending_params.clear();
            pending_returns.clear();
            pending_desc = None;
        }
    }

    // Save final class
    if let Some(ref name) = current_class {
        save_lua_class(data, name, &current_parent, &current_type,
            &current_methods, &current_fields, source_file);
    }
}

fn save_lua_class(
    data: &mut UmbrellaData,
    name: &str,
    parent: &Option<String>,
    type_field: &Option<String>,
    methods: &[Method],
    fields: &[Field],
    source_file: &str,
) {
    data.lua_classes.insert(name.to_string(), LuaClass {
        name: name.to_string(),
        parent: parent.clone(),
        type_field: type_field.clone(),
        methods: methods.to_vec(),
        fields: fields.to_vec(),
        source_file: Some(source_file.to_string()),
        source: "umbrella".to_string(),
    });
}

/// Parse events.lua from Umbrella.
pub fn parse_events(content: &str) -> Vec<Event> {
    let mut events = Vec::new();
    let lines: Vec<&str> = content.lines().collect();

    // Pattern for callback alias:
    // ---@alias Callback_EventName fun(p1:T1,p2:T2)
    let re_alias = Regex::new(r"^---@alias\s+Callback_(\w+)\s+fun\(([^)]*)\)").unwrap();

    // Pattern for event description comment:
    // ---(Multiplayer) (Client) EventName: Description text
    let _re_event_desc = Regex::new(r"^---(.+)").unwrap();

    // Pattern for event table:
    // Events.EventName = {
    let re_event = Regex::new(r"^Events\.(\w+)\s*=\s*\{").unwrap();

    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim();

        // Look for callback alias — just extract params
        if let Some(caps) = re_alias.captures(line) {
            let event_name = caps[1].to_string();
            let params_str = &caps[2];
            let params = parse_fun_params(params_str);

            // Update existing or create new (context/desc comes from Events.X block)
            if let Some(existing) = events.iter_mut().find(|e: &&mut Event| e.name == event_name) {
                existing.params = params;
                existing.callback_type = Some(format!("Callback_{}", event_name));
            } else {
                events.push(Event {
                    name: event_name.clone(),
                    callback_type: Some(format!("Callback_{}", event_name)),
                    params,
                    description: None,
                    context: Vec::new(),
                    deprecated: false,
                });
            }

            i += 1;
            continue;
        }

        // Event table definition
        if let Some(caps) = re_event.captures(line) {
            let event_name = caps[1].to_string();

            // Look backward for description
            let mut desc = None;
            let mut context = Vec::new();
            let mut deprecated = false;

            let mut j = i as i64 - 1;
            while j >= 0 {
                let prev = lines[j as usize].trim();
                if prev.starts_with("---") {
                    let text = prev.trim_start_matches('-').trim();
                    if text.starts_with("@deprecated") {
                        deprecated = true;
                    } else if text.starts_with("@") {
                        // skip other annotations
                    } else if !text.is_empty() {
                        // Check for context tags in any comment line
                        if text.contains("(Multiplayer)") && !context.contains(&"Multiplayer".to_string()) {
                            context.push("Multiplayer".to_string());
                        }
                        if text.contains("(Client)") && !context.contains(&"Client".to_string()) {
                            context.push("Client".to_string());
                        }
                        if text.contains("(Server)") && !context.contains(&"Server".to_string()) {
                            context.push("Server".to_string());
                        }
                        // Use the line with context tags as description, or first non-br line
                        if desc.is_none() && !text.starts_with("<br>") {
                            desc = Some(text.to_string());
                        }
                    }
                } else {
                    break;
                }
                j -= 1;
            }

            // Update existing or add new
            if let Some(existing) = events.iter_mut().find(|e: &&mut Event| e.name == event_name) {
                if desc.is_some() { existing.description = desc; }
                if !context.is_empty() { existing.context = context; }
                existing.deprecated = deprecated;
            } else {
                events.push(Event {
                    name: event_name,
                    callback_type: None,
                    params: Vec::new(),
                    description: desc,
                    context,
                    deprecated,
                });
            }

            i += 1;
            continue;
        }

        i += 1;
    }

    events
}

/// Parse fun(p1:T1,p2:T2) parameter list.
fn parse_fun_params(params_str: &str) -> Vec<Param> {
    if params_str.trim().is_empty() {
        return Vec::new();
    }

    params_str
        .split(',')
        .filter_map(|p| {
            let p = p.trim();
            if let Some((name, ptype)) = p.split_once(':') {
                Some(Param {
                    name: name.trim().to_string(),
                    param_type: ptype.trim().to_string(),
                })
            } else {
                None
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_java_stub() {
        let content = r#"---@meta _

---@class IsoPlayer : IsoLivingCharacter, IHumanVisual
local __IsoPlayer = {}

---@return boolean
function __IsoPlayer:IsRunning() end

---@param dir Vector2
function __IsoPlayer:Move(dir) end

---@param dir Vector2
function __IsoPlayer:MoveUnmodded(dir) end
"#;
        let mut data = UmbrellaData {
            java_classes: IndexMap::new(),
            lua_classes: IndexMap::new(),
            events: Vec::new(),
            global_functions: Vec::new(),
        };
        parse_java_stub(content, "zombie/iso/IsoPlayer.lua", &mut data);

        assert_eq!(data.java_classes.len(), 1);
        let cls = &data.java_classes["IsoPlayer"];
        assert_eq!(cls.simple_name, "IsoPlayer");
        assert_eq!(cls.parent.as_deref(), Some("IsoLivingCharacter"));
        assert_eq!(cls.interfaces, vec!["IHumanVisual"]);
        assert_eq!(cls.methods.len(), 3);
        assert_eq!(cls.methods[0].name, "IsRunning");
        assert_eq!(cls.methods[0].returns, vec!["boolean"]);
        assert_eq!(cls.methods[1].name, "Move");
        assert_eq!(cls.methods[1].params[0].name, "dir");
        assert_eq!(cls.methods[1].params[0].param_type, "Vector2");
    }

    #[test]
    fn test_parse_lua_stub() {
        let content = r#"---@meta

---@class ISPanel : ISUIElement
---@field background boolean
---@field backgroundColor umbrella.RGBA
ISPanel = ISUIElement:derive("ISPanel")
ISPanel.Type = "ISPanel"

function ISPanel:close() end

---@param x number
---@param y number
---@param width number
---@param height number
---@return ISPanel
function ISPanel:new(x, y, width, height) end
"#;
        let mut data = UmbrellaData {
            java_classes: IndexMap::new(),
            lua_classes: IndexMap::new(),
            events: Vec::new(),
            global_functions: Vec::new(),
        };
        parse_lua_stub(content, "client/ISUI/ISPanel.lua", &mut data);

        assert_eq!(data.lua_classes.len(), 1);
        let cls = &data.lua_classes["ISPanel"];
        assert_eq!(cls.parent.as_deref(), Some("ISUIElement"));
        assert_eq!(cls.type_field.as_deref(), Some("ISPanel"));
        assert_eq!(cls.fields.len(), 2);
        assert_eq!(cls.methods.len(), 2);
        assert_eq!(cls.methods[1].name, "new");
        assert_eq!(cls.methods[1].params.len(), 4);
        assert_eq!(cls.methods[1].returns, vec!["ISPanel"]);
    }

    #[test]
    fn test_parse_events() {
        let content = r#"---@meta _

---faction - Name of the faction.<br>username - Username of the faction leader.<br>
---@alias Callback_AcceptedFactionInvite fun(faction:string,username:string)

---(Multiplayer) (Client) AcceptedFactionInvite: Triggered when receiving confirmation.
---<br><br>faction - Name of the faction.<br>username - Username of the faction leader.<br>
Events.AcceptedFactionInvite = {
	---@param callback Callback_AcceptedFactionInvite
	Add = function(callback) end,
	---@param callback Callback_AcceptedFactionInvite
	Remove = function(callback) end,
}
"#;
        let events = parse_events(content);
        assert!(!events.is_empty());
        let ev = events.iter().find(|e| e.name == "AcceptedFactionInvite").unwrap();
        assert_eq!(ev.params.len(), 2);
        assert_eq!(ev.params[0].name, "faction");
        assert_eq!(ev.params[0].param_type, "string");
        assert!(ev.context.contains(&"Multiplayer".to_string()));
        assert!(ev.context.contains(&"Client".to_string()));
    }
}
