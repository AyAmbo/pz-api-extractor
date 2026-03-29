//! Diff engine for comparing two API snapshots.
//!
//! Compares classes, methods, events, and fields between versions
//! to produce a structured diff report.

use crate::types::*;

/// Compare two API snapshots and produce a diff report.
pub fn diff_snapshots(old: &ApiSnapshot, new: &ApiSnapshot) -> DiffReport {
    let java_diff = diff_java_classes(&old.java_classes, &new.java_classes);
    let lua_diff = diff_lua_classes(&old.lua_classes, &new.lua_classes);
    let event_diff = diff_events(&old.events, &new.events);

    // Merge java and lua class diffs
    let mut all_added: Vec<ClassDiff> = Vec::new();
    let mut all_removed: Vec<ClassDiff> = Vec::new();
    let mut all_changed: Vec<ClassDiff> = Vec::new();

    all_added.extend(java_diff.added);
    all_added.extend(lua_diff.added);
    all_removed.extend(java_diff.removed);
    all_removed.extend(lua_diff.removed);
    all_changed.extend(java_diff.changed);
    all_changed.extend(lua_diff.changed);

    let methods_added: usize = all_added.iter().map(|c| c.added_methods.len()).sum::<usize>()
        + all_changed.iter().map(|c| c.added_methods.len()).sum::<usize>();
    let methods_removed: usize = all_removed.iter().map(|c| c.removed_methods.len()).sum::<usize>()
        + all_changed.iter().map(|c| c.removed_methods.len()).sum::<usize>();

    let summary = DiffSummary {
        classes_added: all_added.len(),
        classes_removed: all_removed.len(),
        classes_changed: all_changed.len(),
        methods_added,
        methods_removed,
        events_added: event_diff.added.len(),
        events_removed: event_diff.removed.len(),
        events_changed: event_diff.changed.len(),
    };

    DiffReport {
        from_version: old.version.clone(),
        to_version: new.version.clone(),
        classes: DiffSection {
            added: all_added,
            removed: all_removed,
            changed: all_changed,
        },
        events: event_diff,
        summary,
    }
}

fn diff_java_classes(
    old: &indexmap::IndexMap<String, JavaClass>,
    new: &indexmap::IndexMap<String, JavaClass>,
) -> DiffSection<ClassDiff> {
    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut changed = Vec::new();

    // Find removed and changed
    for (name, old_cls) in old {
        if let Some(new_cls) = new.get(name) {
            let diff = diff_class_methods(name, "java", &old_cls.methods, &new_cls.methods);
            if diff.added_methods.is_empty()
                && diff.removed_methods.is_empty()
                && diff.changed_methods.is_empty()
                && diff.added_fields.is_empty()
                && diff.removed_fields.is_empty()
            {
                continue;
            }
            changed.push(diff);
        } else {
            removed.push(ClassDiff {
                name: name.clone(),
                kind: "java".to_string(),
                added_methods: Vec::new(),
                removed_methods: old_cls.methods.iter().map(|m| m.name.clone()).collect(),
                changed_methods: Vec::new(),
                added_fields: Vec::new(),
                removed_fields: old_cls.fields.iter().map(|f| f.name.clone()).collect(),
            });
        }
    }

    // Find added
    for (name, new_cls) in new {
        if !old.contains_key(name) {
            added.push(ClassDiff {
                name: name.clone(),
                kind: "java".to_string(),
                added_methods: new_cls.methods.iter().map(|m| m.name.clone()).collect(),
                removed_methods: Vec::new(),
                changed_methods: Vec::new(),
                added_fields: new_cls.fields.iter().map(|f| f.name.clone()).collect(),
                removed_fields: Vec::new(),
            });
        }
    }

    DiffSection { added, removed, changed }
}

fn diff_lua_classes(
    old: &indexmap::IndexMap<String, LuaClass>,
    new: &indexmap::IndexMap<String, LuaClass>,
) -> DiffSection<ClassDiff> {
    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut changed = Vec::new();

    for (name, old_cls) in old {
        if let Some(new_cls) = new.get(name) {
            let diff = diff_class_methods(name, "lua", &old_cls.methods, &new_cls.methods);
            if diff.added_methods.is_empty()
                && diff.removed_methods.is_empty()
                && diff.changed_methods.is_empty()
            {
                continue;
            }
            changed.push(diff);
        } else {
            removed.push(ClassDiff {
                name: name.clone(),
                kind: "lua".to_string(),
                added_methods: Vec::new(),
                removed_methods: old_cls.methods.iter().map(|m| m.name.clone()).collect(),
                changed_methods: Vec::new(),
                added_fields: Vec::new(),
                removed_fields: Vec::new(),
            });
        }
    }

    for (name, new_cls) in new {
        if !old.contains_key(name) {
            added.push(ClassDiff {
                name: name.clone(),
                kind: "lua".to_string(),
                added_methods: new_cls.methods.iter().map(|m| m.name.clone()).collect(),
                removed_methods: Vec::new(),
                changed_methods: Vec::new(),
                added_fields: Vec::new(),
                removed_fields: Vec::new(),
            });
        }
    }

    DiffSection { added, removed, changed }
}

fn diff_class_methods(
    class_name: &str,
    kind: &str,
    old_methods: &[Method],
    new_methods: &[Method],
) -> ClassDiff {
    let old_names: std::collections::HashSet<&str> =
        old_methods.iter().map(|m| m.name.as_str()).collect();
    let new_names: std::collections::HashSet<&str> =
        new_methods.iter().map(|m| m.name.as_str()).collect();

    let added: Vec<String> = new_names.difference(&old_names).map(|s| s.to_string()).collect();
    let removed: Vec<String> = old_names.difference(&new_names).map(|s| s.to_string()).collect();

    // Check for signature changes on shared methods
    let mut changed = Vec::new();
    for name in old_names.intersection(&new_names) {
        let old_m: Vec<&Method> = old_methods.iter().filter(|m| m.name == *name).collect();
        let new_m: Vec<&Method> = new_methods.iter().filter(|m| m.name == *name).collect();

        // Compare overload counts
        if old_m.len() != new_m.len() {
            changed.push(MethodDiff {
                name: name.to_string(),
                change: format!("overloads changed: {} -> {}", old_m.len(), new_m.len()),
            });
            continue;
        }

        // Compare parameter counts
        for (om, nm) in old_m.iter().zip(new_m.iter()) {
            if om.params.len() != nm.params.len() {
                changed.push(MethodDiff {
                    name: name.to_string(),
                    change: format!("params changed: {} -> {}", om.params.len(), nm.params.len()),
                });
            } else {
                // Compare param types
                for (op, np) in om.params.iter().zip(nm.params.iter()) {
                    if op.param_type != np.param_type {
                        changed.push(MethodDiff {
                            name: name.to_string(),
                            change: format!("param '{}' type changed: {} -> {}", op.name, op.param_type, np.param_type),
                        });
                        break;
                    }
                }
            }
        }
    }

    ClassDiff {
        name: class_name.to_string(),
        kind: kind.to_string(),
        added_methods: added,
        removed_methods: removed,
        changed_methods: changed,
        added_fields: Vec::new(),
        removed_fields: Vec::new(),
    }
}

fn diff_events(old: &[Event], new: &[Event]) -> DiffSection<EventDiff> {
    let old_names: std::collections::HashSet<&str> =
        old.iter().map(|e| e.name.as_str()).collect();
    let new_names: std::collections::HashSet<&str> =
        new.iter().map(|e| e.name.as_str()).collect();

    let added: Vec<EventDiff> = new_names.difference(&old_names)
        .map(|name| EventDiff {
            name: name.to_string(),
            change: "new event".to_string(),
        })
        .collect();

    let removed: Vec<EventDiff> = old_names.difference(&new_names)
        .map(|name| EventDiff {
            name: name.to_string(),
            change: "removed".to_string(),
        })
        .collect();

    let mut changed = Vec::new();
    for name in old_names.intersection(&new_names) {
        let old_ev = old.iter().find(|e| e.name == *name).unwrap();
        let new_ev = new.iter().find(|e| e.name == *name).unwrap();

        if old_ev.params.len() != new_ev.params.len() {
            changed.push(EventDiff {
                name: name.to_string(),
                change: format!("params changed: {} -> {}", old_ev.params.len(), new_ev.params.len()),
            });
        } else {
            for (op, np) in old_ev.params.iter().zip(new_ev.params.iter()) {
                if op.param_type != np.param_type || op.name != np.name {
                    changed.push(EventDiff {
                        name: name.to_string(),
                        change: format!("param changed: {}:{} -> {}:{}", op.name, op.param_type, np.name, np.param_type),
                    });
                    break;
                }
            }
        }
    }

    DiffSection { added, removed, changed }
}

/// Generate deprecation rules from a diff report.
/// Methods/classes removed in new version become deprecation warnings.
pub fn generate_deprecation_rules(diff: &DiffReport) -> Vec<DeprecationRule> {
    let mut rules = Vec::new();

    // Removed classes
    for cls in &diff.classes.removed {
        rules.push(DeprecationRule {
            pattern: format!(r"\b{}\b", regex::escape(&cls.name)),
            message: format!("{} was removed in {}", cls.name, diff.to_version),
            suggestion: format!("This {} class is no longer available in {}", cls.kind, diff.to_version),
            severity: "warning".to_string(),
            source: "auto-diff".to_string(),
        });
    }

    // Removed methods from changed classes
    for cls in &diff.classes.changed {
        for method in &cls.removed_methods {
            rules.push(DeprecationRule {
                pattern: format!(r"{}[:\.]{}[\s(]", regex::escape(&cls.name), regex::escape(method)),
                message: format!("{}:{} was removed in {}", cls.name, method, diff.to_version),
                suggestion: format!("Check {} API for replacement", diff.to_version),
                severity: "warning".to_string(),
                source: "auto-diff".to_string(),
            });
        }

        // Changed method signatures
        for method_diff in &cls.changed_methods {
            rules.push(DeprecationRule {
                pattern: format!(r"{}[:\.]{}[\s(]", regex::escape(&cls.name), regex::escape(&method_diff.name)),
                message: format!("{}:{} signature changed in {}: {}", cls.name, method_diff.name, diff.to_version, method_diff.change),
                suggestion: format!("Update call to match new signature in {}", diff.to_version),
                severity: "info".to_string(),
                source: "auto-diff".to_string(),
            });
        }
    }

    // Removed events
    for ev in &diff.events.removed {
        rules.push(DeprecationRule {
            pattern: format!(r"Events\.{}", regex::escape(&ev.name)),
            message: format!("Event {} was removed in {}", ev.name, diff.to_version),
            suggestion: format!("Check {} event list for replacement", diff.to_version),
            severity: "error".to_string(),
            source: "auto-diff".to_string(),
        });
    }

    // Changed events
    for ev in &diff.events.changed {
        rules.push(DeprecationRule {
            pattern: format!(r"Events\.{}", regex::escape(&ev.name)),
            message: format!("Event {} changed in {}: {}", ev.name, diff.to_version, ev.change),
            suggestion: format!("Update callback signature for {}", diff.to_version),
            severity: "warning".to_string(),
            source: "auto-diff".to_string(),
        });
    }

    rules
}

#[cfg(test)]
mod tests {
    use super::*;
    use indexmap::IndexMap;

    fn make_snapshot(version: &str) -> ApiSnapshot {
        ApiSnapshot {
            version: version.to_string(),
            svn_revision: None,
            java_classes: IndexMap::new(),
            lua_classes: IndexMap::new(),
            events: Vec::new(),
            global_functions: Vec::new(),
            stats: SnapshotStats {
                java_class_count: 0,
                lua_class_count: 0,
                event_count: 0,
                java_method_count: 0,
                lua_method_count: 0,
                global_function_count: 0,
            },
        }
    }

    #[test]
    fn test_diff_added_class() {
        let old = make_snapshot("B41");
        let mut new = make_snapshot("B42");
        new.java_classes.insert("NewClass".to_string(), JavaClass {
            qualified_name: "zombie.NewClass".to_string(),
            simple_name: "NewClass".to_string(),
            parent: None,
            interfaces: Vec::new(),
            methods: vec![Method {
                name: "doStuff".to_string(),
                params: Vec::new(),
                returns: Vec::new(),
                description: None,
                overload_index: 0,
                annotations: Vec::new(),
            }],
            fields: Vec::new(),
            lua_exposed: true,
            source: "umbrella".to_string(),
        });

        let report = diff_snapshots(&old, &new);
        assert_eq!(report.summary.classes_added, 1);
        assert_eq!(report.classes.added[0].name, "NewClass");
    }

    #[test]
    fn test_diff_removed_method() {
        let mut old = make_snapshot("B41");
        let mut new = make_snapshot("B42");

        let methods_old = vec![
            Method { name: "doA".to_string(), params: Vec::new(), returns: Vec::new(), description: None, overload_index: 0, annotations: Vec::new() },
            Method { name: "doB".to_string(), params: Vec::new(), returns: Vec::new(), description: None, overload_index: 0, annotations: Vec::new() },
        ];
        let methods_new = vec![
            Method { name: "doA".to_string(), params: Vec::new(), returns: Vec::new(), description: None, overload_index: 0, annotations: Vec::new() },
        ];

        old.java_classes.insert("TestClass".to_string(), JavaClass {
            qualified_name: "zombie.TestClass".to_string(),
            simple_name: "TestClass".to_string(),
            parent: None, interfaces: Vec::new(),
            methods: methods_old, fields: Vec::new(),
            lua_exposed: true, source: "umbrella".to_string(),
        });
        new.java_classes.insert("TestClass".to_string(), JavaClass {
            qualified_name: "zombie.TestClass".to_string(),
            simple_name: "TestClass".to_string(),
            parent: None, interfaces: Vec::new(),
            methods: methods_new, fields: Vec::new(),
            lua_exposed: true, source: "umbrella".to_string(),
        });

        let report = diff_snapshots(&old, &new);
        assert_eq!(report.summary.classes_changed, 1);
        assert!(report.classes.changed[0].removed_methods.contains(&"doB".to_string()));

        let rules = generate_deprecation_rules(&report);
        assert!(rules.iter().any(|r| r.message.contains("doB")));
    }

    #[test]
    fn test_diff_events() {
        let mut old = make_snapshot("B41");
        let mut new = make_snapshot("B42");

        old.events.push(Event {
            name: "OldEvent".to_string(),
            callback_type: None, params: Vec::new(),
            description: None, context: Vec::new(), deprecated: false,
        });
        new.events.push(Event {
            name: "NewEvent".to_string(),
            callback_type: None, params: Vec::new(),
            description: None, context: Vec::new(), deprecated: false,
        });

        let report = diff_snapshots(&old, &new);
        assert_eq!(report.summary.events_added, 1);
        assert_eq!(report.summary.events_removed, 1);
    }
}
