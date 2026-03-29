//! Output generators for API snapshots and diff reports.
//!
//! Generates:
//! - JSON snapshot files
//! - Markdown documentation
//! - Deprecation rules JSON for Project Modzboid

use std::path::Path;
use std::io::Write;
use anyhow::Result;

use crate::types::*;

/// Save an API snapshot to JSON.
pub fn save_snapshot_json(snapshot: &ApiSnapshot, path: &Path) -> Result<()> {
    let json = serde_json::to_string_pretty(snapshot)?;
    let mut f = std::fs::File::create(path)?;
    f.write_all(json.as_bytes())?;
    Ok(())
}

/// Load an API snapshot from JSON.
pub fn load_snapshot_json(path: &Path) -> Result<ApiSnapshot> {
    let content = std::fs::read_to_string(path)?;
    let snapshot: ApiSnapshot = serde_json::from_str(&content)?;
    Ok(snapshot)
}

/// Save a diff report to JSON.
pub fn save_diff_json(report: &DiffReport, path: &Path) -> Result<()> {
    let json = serde_json::to_string_pretty(report)?;
    let mut f = std::fs::File::create(path)?;
    f.write_all(json.as_bytes())?;
    Ok(())
}

/// Save deprecation rules to JSON (for Project Modzboid's Inspector).
pub fn save_deprecation_rules(rules: &[DeprecationRule], path: &Path) -> Result<()> {
    let json = serde_json::to_string_pretty(rules)?;
    let mut f = std::fs::File::create(path)?;
    f.write_all(json.as_bytes())?;
    Ok(())
}

/// Generate Markdown documentation for an API snapshot.
pub fn generate_markdown_docs(snapshot: &ApiSnapshot, output_dir: &Path) -> Result<()> {
    std::fs::create_dir_all(output_dir)?;

    // Index page
    generate_index(snapshot, output_dir)?;

    // Java classes
    let java_dir = output_dir.join("java");
    std::fs::create_dir_all(&java_dir)?;
    for (name, cls) in &snapshot.java_classes {
        generate_java_class_doc(name, cls, &java_dir)?;
    }

    // Lua classes
    let lua_dir = output_dir.join("lua");
    std::fs::create_dir_all(&lua_dir)?;
    for (name, cls) in &snapshot.lua_classes {
        generate_lua_class_doc(name, cls, &lua_dir)?;
    }

    // Events
    generate_events_doc(&snapshot.events, output_dir)?;

    // Global functions
    generate_globals_doc(&snapshot.global_functions, output_dir)?;

    Ok(())
}

fn generate_index(snapshot: &ApiSnapshot, dir: &Path) -> Result<()> {
    let mut f = std::fs::File::create(dir.join("index.md"))?;
    writeln!(f, "# Project Zomboid API Reference — {}", snapshot.version)?;
    writeln!(f)?;
    writeln!(f, "SVN Revision: {}", snapshot.svn_revision.unwrap_or(0))?;
    writeln!(f)?;
    writeln!(f, "## Stats")?;
    writeln!(f, "- Java classes: {}", snapshot.stats.java_class_count)?;
    writeln!(f, "- Lua classes: {}", snapshot.stats.lua_class_count)?;
    writeln!(f, "- Events: {}", snapshot.stats.event_count)?;
    writeln!(f, "- Java methods: {}", snapshot.stats.java_method_count)?;
    writeln!(f, "- Lua methods: {}", snapshot.stats.lua_method_count)?;
    writeln!(f, "- Global functions: {}", snapshot.stats.global_function_count)?;
    writeln!(f)?;

    writeln!(f, "## Java Classes")?;
    writeln!(f)?;
    let mut java_names: Vec<&str> = snapshot.java_classes.keys().map(|s| s.as_str()).collect();
    java_names.sort();
    for name in java_names {
        writeln!(f, "- [{}](java/{}.md)", name, name)?;
    }

    writeln!(f)?;
    writeln!(f, "## Lua Classes")?;
    writeln!(f)?;
    let mut lua_names: Vec<&str> = snapshot.lua_classes.keys().map(|s| s.as_str()).collect();
    lua_names.sort();
    for name in lua_names {
        writeln!(f, "- [{}](lua/{}.md)", name, name)?;
    }

    writeln!(f)?;
    writeln!(f, "## [Events](events.md)")?;
    writeln!(f)?;
    writeln!(f, "## [Global Functions](globals.md)")?;

    Ok(())
}

fn generate_java_class_doc(name: &str, cls: &JavaClass, dir: &Path) -> Result<()> {
    let mut f = std::fs::File::create(dir.join(format!("{}.md", name)))?;

    writeln!(f, "# {}", name)?;
    writeln!(f)?;
    writeln!(f, "**Package:** `{}`", cls.qualified_name)?;
    if let Some(ref parent) = cls.parent {
        writeln!(f, "**Extends:** `{}`", parent)?;
    }
    if !cls.interfaces.is_empty() {
        writeln!(f, "**Implements:** {}", cls.interfaces.iter()
            .map(|i| format!("`{}`", i)).collect::<Vec<_>>().join(", "))?;
    }
    writeln!(f)?;

    // Fields
    if !cls.fields.is_empty() {
        writeln!(f, "## Fields")?;
        writeln!(f)?;
        writeln!(f, "| Name | Type | Description |")?;
        writeln!(f, "|------|------|-------------|")?;
        for field in &cls.fields {
            writeln!(f, "| `{}` | `{}` | {} |",
                field.name, field.field_type,
                field.description.as_deref().unwrap_or(""))?;
        }
        writeln!(f)?;
    }

    // Methods
    if !cls.methods.is_empty() {
        writeln!(f, "## Methods")?;
        writeln!(f)?;

        // Group overloads
        let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
        for method in &cls.methods {
            if !seen.insert(&method.name) {
                continue; // Already wrote header for this method
            }

            let overloads: Vec<&Method> = cls.methods.iter()
                .filter(|m| m.name == method.name)
                .collect();

            writeln!(f, "### `{}`", method.name)?;
            writeln!(f)?;

            if let Some(ref desc) = method.description {
                writeln!(f, "{}", desc)?;
                writeln!(f)?;
            }

            for (i, ovl) in overloads.iter().enumerate() {
                if overloads.len() > 1 {
                    writeln!(f, "**Overload {}:**", i + 1)?;
                }

                let params_str: String = ovl.params.iter()
                    .map(|p| format!("{}: {}", p.name, p.param_type))
                    .collect::<Vec<_>>()
                    .join(", ");
                let return_str = if ovl.returns.is_empty() {
                    "void".to_string()
                } else {
                    ovl.returns.join(", ")
                };

                writeln!(f, "```lua")?;
                writeln!(f, "function {}:{}({}) -> {}", name, method.name, params_str, return_str)?;
                writeln!(f, "```")?;
                writeln!(f)?;
            }

            if !method.annotations.is_empty() {
                writeln!(f, "Annotations: {}", method.annotations.join(", "))?;
                writeln!(f)?;
            }
        }
    }

    Ok(())
}

fn generate_lua_class_doc(name: &str, cls: &LuaClass, dir: &Path) -> Result<()> {
    let mut f = std::fs::File::create(dir.join(format!("{}.md", name)))?;

    writeln!(f, "# {}", name)?;
    writeln!(f)?;
    if let Some(ref parent) = cls.parent {
        writeln!(f, "**Extends:** `{}`", parent)?;
    }
    if let Some(ref tf) = cls.type_field {
        writeln!(f, "**Type:** `{}`", tf)?;
    }
    if let Some(ref src) = cls.source_file {
        writeln!(f, "**Source:** `{}`", src)?;
    }
    writeln!(f)?;

    // Fields
    if !cls.fields.is_empty() {
        writeln!(f, "## Fields")?;
        writeln!(f)?;
        writeln!(f, "| Name | Type | Description |")?;
        writeln!(f, "|------|------|-------------|")?;
        for field in &cls.fields {
            writeln!(f, "| `{}` | `{}` | {} |",
                field.name, field.field_type,
                field.description.as_deref().unwrap_or(""))?;
        }
        writeln!(f)?;
    }

    // Methods
    if !cls.methods.is_empty() {
        writeln!(f, "## Methods")?;
        writeln!(f)?;
        for method in &cls.methods {
            let params_str: String = method.params.iter()
                .map(|p| format!("{}: {}", p.name, p.param_type))
                .collect::<Vec<_>>()
                .join(", ");
            let return_str = if method.returns.is_empty() {
                "void".to_string()
            } else {
                method.returns.join(", ")
            };

            writeln!(f, "### `{}`", method.name)?;
            writeln!(f)?;
            writeln!(f, "```lua")?;
            writeln!(f, "function {}:{}({}) -> {}", name, method.name, params_str, return_str)?;
            writeln!(f, "```")?;
            writeln!(f)?;
        }
    }

    Ok(())
}

fn generate_events_doc(events: &[Event], dir: &Path) -> Result<()> {
    let mut f = std::fs::File::create(dir.join("events.md"))?;

    writeln!(f, "# Events")?;
    writeln!(f)?;
    writeln!(f, "Total: {} events", events.len())?;
    writeln!(f)?;

    let mut sorted = events.to_vec();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));

    for event in &sorted {
        writeln!(f, "## {}", event.name)?;
        writeln!(f)?;

        if !event.context.is_empty() {
            writeln!(f, "**Context:** {}", event.context.join(", "))?;
        }
        if event.deprecated {
            writeln!(f, "**DEPRECATED**")?;
        }
        writeln!(f)?;

        if let Some(ref desc) = event.description {
            writeln!(f, "{}", desc)?;
            writeln!(f)?;
        }

        if !event.params.is_empty() {
            writeln!(f, "**Parameters:**")?;
            for p in &event.params {
                writeln!(f, "- `{}`: `{}`", p.name, p.param_type)?;
            }
            writeln!(f)?;
        }

        writeln!(f, "```lua")?;
        let params_str: String = event.params.iter()
            .map(|p| p.name.clone())
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(f, "Events.{}.Add(function({}) end)", event.name, params_str)?;
        writeln!(f, "```")?;
        writeln!(f)?;
    }

    Ok(())
}

fn generate_globals_doc(funcs: &[GlobalFunction], dir: &Path) -> Result<()> {
    let mut f = std::fs::File::create(dir.join("globals.md"))?;

    writeln!(f, "# Global Functions")?;
    writeln!(f)?;
    writeln!(f, "Total: {} functions", funcs.len())?;
    writeln!(f)?;

    let mut sorted = funcs.to_vec();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));

    for func in &sorted {
        let params_str: String = func.params.iter()
            .map(|p| format!("{}: {}", p.name, p.param_type))
            .collect::<Vec<_>>()
            .join(", ");

        writeln!(f, "### `{}`", func.name)?;
        writeln!(f)?;
        writeln!(f, "```lua")?;
        writeln!(f, "function {}({})", func.name, params_str)?;
        writeln!(f, "```")?;
        if let Some(ref desc) = func.description {
            writeln!(f, "{}", desc)?;
        }
        writeln!(f, "Source: `{}`", func.source)?;
        writeln!(f)?;
    }

    Ok(())
}

/// Generate a Markdown diff report.
pub fn generate_diff_markdown(report: &DiffReport, path: &Path) -> Result<()> {
    let mut f = std::fs::File::create(path)?;

    writeln!(f, "# API Changes: {} -> {}", report.from_version, report.to_version)?;
    writeln!(f)?;
    writeln!(f, "## Summary")?;
    writeln!(f, "- Classes added: {}", report.summary.classes_added)?;
    writeln!(f, "- Classes removed: {}", report.summary.classes_removed)?;
    writeln!(f, "- Classes changed: {}", report.summary.classes_changed)?;
    writeln!(f, "- Methods added: {}", report.summary.methods_added)?;
    writeln!(f, "- Methods removed: {}", report.summary.methods_removed)?;
    writeln!(f, "- Events added: {}", report.summary.events_added)?;
    writeln!(f, "- Events removed: {}", report.summary.events_removed)?;
    writeln!(f, "- Events changed: {}", report.summary.events_changed)?;
    writeln!(f)?;

    if !report.classes.removed.is_empty() {
        writeln!(f, "## Removed Classes")?;
        for cls in &report.classes.removed {
            writeln!(f, "- `{}` ({})", cls.name, cls.kind)?;
        }
        writeln!(f)?;
    }

    if !report.classes.added.is_empty() {
        writeln!(f, "## New Classes")?;
        for cls in &report.classes.added {
            writeln!(f, "- `{}` ({}) — {} methods", cls.name, cls.kind, cls.added_methods.len())?;
        }
        writeln!(f)?;
    }

    if !report.classes.changed.is_empty() {
        writeln!(f, "## Changed Classes")?;
        for cls in &report.classes.changed {
            writeln!(f, "### `{}`", cls.name)?;
            if !cls.removed_methods.is_empty() {
                writeln!(f, "**Removed methods:** {}", cls.removed_methods.join(", "))?;
            }
            if !cls.added_methods.is_empty() {
                writeln!(f, "**New methods:** {}", cls.added_methods.join(", "))?;
            }
            for md in &cls.changed_methods {
                writeln!(f, "**Changed:** `{}` — {}", md.name, md.change)?;
            }
            writeln!(f)?;
        }
    }

    if !report.events.removed.is_empty() {
        writeln!(f, "## Removed Events")?;
        for ev in &report.events.removed {
            writeln!(f, "- `{}`", ev.name)?;
        }
        writeln!(f)?;
    }

    if !report.events.added.is_empty() {
        writeln!(f, "## New Events")?;
        for ev in &report.events.added {
            writeln!(f, "- `{}`", ev.name)?;
        }
        writeln!(f)?;
    }

    if !report.events.changed.is_empty() {
        writeln!(f, "## Changed Events")?;
        for ev in &report.events.changed {
            writeln!(f, "- `{}`: {}", ev.name, ev.change)?;
        }
    }

    Ok(())
}
