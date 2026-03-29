use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

/// Complete API snapshot for a PZ version.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiSnapshot {
    /// Game version identifier (e.g. "B42.15.2", "B41.78")
    pub version: String,
    /// SVN revision number
    pub svn_revision: Option<u32>,
    /// Java-exposed classes (zombie.iso.IsoPlayer etc)
    pub java_classes: IndexMap<String, JavaClass>,
    /// Lua-side classes (ISPanel, ISButton etc)
    pub lua_classes: IndexMap<String, LuaClass>,
    /// Events (Events.OnPlayerDeath etc)
    pub events: Vec<Event>,
    /// Global functions exposed to Lua
    pub global_functions: Vec<GlobalFunction>,
    /// Stats
    pub stats: SnapshotStats,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotStats {
    pub java_class_count: usize,
    pub lua_class_count: usize,
    pub event_count: usize,
    pub java_method_count: usize,
    pub lua_method_count: usize,
    pub global_function_count: usize,
}

/// A Java class exposed to Lua.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JavaClass {
    /// Fully qualified Java name (zombie.iso.IsoPlayer)
    pub qualified_name: String,
    /// Simple name (IsoPlayer)
    pub simple_name: String,
    /// Parent class
    pub parent: Option<String>,
    /// Implemented interfaces
    pub interfaces: Vec<String>,
    /// Methods exposed to Lua
    pub methods: Vec<Method>,
    /// Fields
    pub fields: Vec<Field>,
    /// Whether this class is directly accessible from Lua
    pub lua_exposed: bool,
    /// Source: "umbrella", "bytecode", or "both"
    pub source: String,
}

/// A Lua-side class (ISPanel, ISBaseObject etc).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LuaClass {
    /// Class name (ISPanel)
    pub name: String,
    /// Parent class (ISUIElement for ISPanel)
    pub parent: Option<String>,
    /// Type field value (e.g. "ISPanel")
    pub type_field: Option<String>,
    /// Methods defined on this class
    pub methods: Vec<Method>,
    /// Fields
    pub fields: Vec<Field>,
    /// Source file path
    pub source_file: Option<String>,
    /// Source: "umbrella", "game_lua", or "both"
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Method {
    pub name: String,
    pub params: Vec<Param>,
    pub returns: Vec<String>,
    pub description: Option<String>,
    /// Multiple overloads may exist (Java method overloading)
    pub overload_index: u32,
    /// Annotations found on this method
    pub annotations: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Param {
    pub name: String,
    pub param_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Field {
    pub name: String,
    pub field_type: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    /// Event name (OnPlayerDeath)
    pub name: String,
    /// Callback type alias
    pub callback_type: Option<String>,
    /// Callback parameters
    pub params: Vec<Param>,
    /// Description/documentation
    pub description: Option<String>,
    /// Context tags (Multiplayer, Client, Server)
    pub context: Vec<String>,
    /// Whether deprecated
    pub deprecated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GlobalFunction {
    pub name: String,
    pub params: Vec<Param>,
    pub returns: Vec<String>,
    pub description: Option<String>,
    pub source: String,
}

// --- Diff types ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffReport {
    pub from_version: String,
    pub to_version: String,
    pub classes: DiffSection<ClassDiff>,
    pub events: DiffSection<EventDiff>,
    pub summary: DiffSummary,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffSection<T> {
    pub added: Vec<T>,
    pub removed: Vec<T>,
    pub changed: Vec<T>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClassDiff {
    pub name: String,
    pub kind: String, // "java" or "lua"
    pub added_methods: Vec<String>,
    pub removed_methods: Vec<String>,
    pub changed_methods: Vec<MethodDiff>,
    pub added_fields: Vec<String>,
    pub removed_fields: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MethodDiff {
    pub name: String,
    pub change: String, // description of what changed
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventDiff {
    pub name: String,
    pub change: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffSummary {
    pub classes_added: usize,
    pub classes_removed: usize,
    pub classes_changed: usize,
    pub methods_added: usize,
    pub methods_removed: usize,
    pub events_added: usize,
    pub events_removed: usize,
    pub events_changed: usize,
}

/// Deprecation rule for the Inspector's Lua checker.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeprecationRule {
    pub pattern: String,
    pub message: String,
    pub suggestion: String,
    pub severity: String,
    pub source: String, // "auto-diff" or "manual"
}
