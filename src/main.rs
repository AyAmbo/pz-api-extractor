mod types;
mod umbrella_parser;
mod game_lua_scanner;
mod java_parser;
mod diff;
mod output;
mod descriptions;
mod type_inference;
mod lua_type_inference;
mod auto_updater;

use std::path::PathBuf;
use anyhow::Result;
use clap::{Parser, Subcommand};
use indexmap::IndexMap;

use types::*;

#[derive(Parser)]
#[command(name = "pz-api-extractor")]
#[command(about = "Extract, document, and diff Project Zomboid's Lua/Java API surface")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Extract API from Umbrella type stubs
    Umbrella {
        /// Path to Umbrella library/ directory
        #[arg(short, long)]
        path: PathBuf,
        /// Output JSON snapshot file
        #[arg(short, long, default_value = "api-snapshot.json")]
        output: PathBuf,
        /// Game version label (e.g. "B42.15.2")
        #[arg(short, long, default_value = "unknown")]
        version: String,
    },
    /// Scan PZ game Lua files
    GameLua {
        /// Path to PZ game root (containing media/lua/)
        #[arg(short, long)]
        path: PathBuf,
        /// Output JSON file
        #[arg(short, long, default_value = "game-lua.json")]
        output: PathBuf,
        /// Game version label
        #[arg(short, long, default_value = "unknown")]
        version: String,
    },
    /// Parse Java classes from projectzomboid.jar
    JavaClasses {
        /// Path to projectzomboid.jar
        #[arg(short, long)]
        jar: PathBuf,
        /// Output JSON file
        #[arg(short, long, default_value = "java-classes.json")]
        output: PathBuf,
    },
    /// Full extraction: Umbrella + game Lua + Java jar -> complete snapshot
    Extract {
        /// Path to Umbrella library/ directory
        #[arg(long)]
        umbrella: PathBuf,
        /// Path to PZ game root
        #[arg(long)]
        game: PathBuf,
        /// Output JSON snapshot file
        #[arg(short, long, default_value = "api-snapshot.json")]
        output: PathBuf,
        /// Game version label
        #[arg(short, long, default_value = "unknown")]
        version: String,
        /// Also generate Markdown docs
        #[arg(long)]
        docs: Option<PathBuf>,
        /// Fill heuristic descriptions for undescribed methods before saving
        #[arg(long)]
        fill_descriptions: bool,
        /// Infer return types from Lua source bodies for methods with empty returns
        #[arg(long)]
        infer_returns: bool,
        /// Infer parameter types from Lua source bodies for params typed as `any`
        #[arg(long)]
        infer_types: bool,
    },
    /// Diff two API snapshots
    Diff {
        /// Old version snapshot JSON
        #[arg(long)]
        old: PathBuf,
        /// New version snapshot JSON
        #[arg(long)]
        new: PathBuf,
        /// Output diff report JSON
        #[arg(short, long, default_value = "diff-report.json")]
        output: PathBuf,
        /// Also output deprecation rules JSON
        #[arg(long)]
        rules: Option<PathBuf>,
        /// Also output Markdown diff report
        #[arg(long)]
        markdown: Option<PathBuf>,
    },
    /// Generate Markdown docs from a snapshot
    Docs {
        /// API snapshot JSON file
        #[arg(short, long)]
        snapshot: PathBuf,
        /// Output directory for docs
        #[arg(short, long, default_value = "api-docs")]
        output: PathBuf,
    },
    /// Print stats about an API snapshot
    Stats {
        /// API snapshot JSON file
        #[arg(short, long)]
        snapshot: PathBuf,
    },
    /// Print a human-readable changelog from a diff report
    Changelog {
        /// Diff report JSON produced by the `diff` subcommand
        #[arg(long)]
        diff: PathBuf,
    },
    /// Scan a mod for deprecated B41 APIs and optionally migrate it to B42
    UpdateMod {
        /// Path to the mod's root directory (contains *.lua files)
        #[arg(long)]
        mod_path: PathBuf,
        /// B41 API snapshot JSON (old version)
        #[arg(long)]
        old_snapshot: PathBuf,
        /// B42 API snapshot JSON (new version)
        #[arg(long)]
        new_snapshot: PathBuf,
        /// Only report what would change, do not write any files (default)
        #[arg(long, default_value_t = false)]
        dry_run: bool,
        /// Actually apply safe migrations (creates <mod>.b41bak/ directory backup)
        #[arg(long, default_value_t = false)]
        apply: bool,
        /// Save the generated migration map to a JSON file for later reuse
        #[arg(long)]
        save_map: Option<PathBuf>,
        /// Load a previously saved migration map instead of recomputing from snapshots
        #[arg(long)]
        load_map: Option<PathBuf>,
        /// Show N lines of surrounding context for each reported change
        #[arg(long, default_value_t = 0)]
        context: u32,
        /// Path to a known-migrations.json file with hand-curated renames to merge in
        #[arg(long)]
        known_migrations: Option<PathBuf>,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Commands::Umbrella { path, output, version } => {
            cmd_umbrella(&path, &output, &version)
        }
        Commands::GameLua { path, output, version } => {
            cmd_game_lua(&path, &output, &version)
        }
        Commands::JavaClasses { jar, output } => {
            cmd_java_classes(&jar, &output)
        }
        Commands::Extract { umbrella, game, output, version, docs, fill_descriptions, infer_returns, infer_types } => {
            cmd_extract(&umbrella, &game, &output, &version, docs.as_deref(), fill_descriptions, infer_returns, infer_types)
        }
        Commands::Diff { old, new, output, rules, markdown } => {
            cmd_diff(&old, &new, &output, rules.as_deref(), markdown.as_deref())
        }
        Commands::Docs { snapshot, output } => {
            cmd_docs(&snapshot, &output)
        }
        Commands::Stats { snapshot } => {
            cmd_stats(&snapshot)
        }
        Commands::Changelog { diff } => {
            cmd_changelog(&diff)
        }
        Commands::UpdateMod { mod_path, old_snapshot, new_snapshot, dry_run, apply, save_map, load_map, context, known_migrations } => {
            auto_updater::cmd_update_mod(
                &mod_path,
                &old_snapshot,
                &new_snapshot,
                dry_run,
                apply,
                save_map.as_deref(),
                load_map.as_deref(),
                context,
                known_migrations.as_deref(),
            )
        }
    }
}

fn cmd_umbrella(path: &PathBuf, output: &PathBuf, version: &str) -> Result<()> {
    eprintln!("Parsing Umbrella stubs from {:?}...", path);
    let data = umbrella_parser::parse_umbrella(path)?;

    let snapshot = build_snapshot_from_umbrella(data, version);
    print_snapshot_stats(&snapshot);

    output::save_snapshot_json(&snapshot, output)?;
    eprintln!("Snapshot saved to {:?}", output);
    Ok(())
}

fn cmd_game_lua(path: &PathBuf, output: &PathBuf, version: &str) -> Result<()> {
    eprintln!("Scanning game Lua files from {:?}...", path);
    let data = game_lua_scanner::scan_game_lua(path)?;

    eprintln!("Found {} Lua classes, {} global functions, {} event hooks",
        data.lua_classes.len(), data.global_functions.len(), data.event_hooks.len());

    let snapshot = build_snapshot_from_game_lua(data, version);
    output::save_snapshot_json(&snapshot, output)?;
    eprintln!("Snapshot saved to {:?}", output);
    Ok(())
}

fn cmd_java_classes(jar: &PathBuf, output: &PathBuf) -> Result<()> {
    eprintln!("Parsing Java classes from {:?}...", jar);
    let data = java_parser::parse_jar(jar)?;

    eprintln!("Total classes: {}", data.total_classes);
    eprintln!("PZ game classes parsed: {}", data.classes.len());
    eprintln!("Lua-annotated classes: {}", data.lua_exposed_count);

    let json = serde_json::to_string_pretty(&JavaClassesSummary {
        total_classes: data.total_classes,
        pz_classes: data.classes.len(),
        lua_annotated: data.lua_exposed_count,
        classes: data.classes.values().map(|c| JavaClassSummary {
            qualified_name: c.qualified_name.clone(),
            simple_name: c.simple_name.clone(),
            parent: c.parent.clone(),
            has_lua_annotations: c.has_lua_annotations,
            method_count: c.methods.len(),
            lua_method_count: c.methods.iter().filter(|m| m.is_lua_method).count(),
        }).collect(),
    })?;
    std::fs::write(output, json)?;
    eprintln!("Summary saved to {:?}", output);
    Ok(())
}

fn cmd_extract(umbrella: &PathBuf, game: &PathBuf, output: &PathBuf, version: &str, docs: Option<&std::path::Path>, fill_descs: bool, infer_returns: bool, infer_types: bool) -> Result<()> {
    eprintln!("=== Full API Extraction ===");

    // 1. Parse Umbrella
    eprintln!("Step 1: Parsing Umbrella stubs...");
    let umb_data = umbrella_parser::parse_umbrella(umbrella)?;
    eprintln!("  {} Java classes, {} Lua classes, {} events",
        umb_data.java_classes.len(), umb_data.lua_classes.len(), umb_data.events.len());

    // 2. Scan game Lua
    eprintln!("Step 2: Scanning game Lua files...");
    let game_data = game_lua_scanner::scan_game_lua(game)?;
    eprintln!("  {} Lua classes, {} global functions, {} event hooks",
        game_data.lua_classes.len(), game_data.global_functions.len(), game_data.event_hooks.len());

    // 3. Parse Java jar
    let jar_path = game.join("projectzomboid.jar");
    let java_data = if jar_path.exists() {
        eprintln!("Step 3: Parsing Java classes from jar...");
        let data = java_parser::parse_jar(&jar_path)?;
        eprintln!("  {} total classes, {} PZ classes, {} Lua-annotated",
            data.total_classes, data.classes.len(), data.lua_exposed_count);
        Some(data)
    } else {
        eprintln!("Step 3: No projectzomboid.jar found, skipping Java parsing");
        None
    };

    // 4. Read SVN revision
    let svn = std::fs::read_to_string(game.join("SVNRevision.txt"))
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok());

    // 5. Merge everything into one snapshot
    eprintln!("Step 4: Merging data...");
    let mut snapshot = merge_all_sources(umb_data, game_data, java_data, version, svn);
    print_snapshot_stats(&snapshot);

    // 5b. Optionally fill heuristic descriptions
    if fill_descs {
        eprintln!("Step 4b: Filling heuristic descriptions...");
        descriptions::fill_descriptions(&mut snapshot);
    }

    // 5c. Optionally infer return types from game Lua source
    if infer_returns {
        eprintln!("Step 4c: Inferring return types from Lua source...");
        let inferences = type_inference::infer_return_types(game);
        eprintln!("  Found {} inferred returns across Lua methods", inferences.len());
        let filled = type_inference::apply_return_types(&mut snapshot, &inferences);
        eprintln!("  Filled {} previously-empty return annotations", filled);
    }

    // 5d. Optionally infer parameter types from game Lua source
    if infer_types {
        eprintln!("Step 4d: Inferring parameter types from Lua source...");
        let inferences = lua_type_inference::infer_param_types(game)?;
        eprintln!("  Found {} inferred param types", inferences.len());
        lua_type_inference::print_inference_stats(&inferences);
        lua_type_inference::apply_param_types(&mut snapshot, &inferences);
    }

    // 6. Save
    output::save_snapshot_json(&snapshot, output)?;
    eprintln!("Snapshot saved to {:?}", output);

    // 7. Generate docs if requested
    if let Some(docs_dir) = docs {
        eprintln!("Step 5: Generating Markdown docs...");
        output::generate_markdown_docs(&snapshot, docs_dir)?;
        eprintln!("Docs saved to {:?}", docs_dir);
    }

    Ok(())
}

fn cmd_diff(old: &PathBuf, new: &PathBuf, output: &PathBuf, rules: Option<&std::path::Path>, markdown: Option<&std::path::Path>) -> Result<()> {
    eprintln!("Loading snapshots...");
    let old_snap = output::load_snapshot_json(old)?;
    let new_snap = output::load_snapshot_json(new)?;
    eprintln!("Diffing {} vs {}...", old_snap.version, new_snap.version);

    let report = diff::diff_snapshots(&old_snap, &new_snap);

    eprintln!("Changes:");
    eprintln!("  Classes: +{} -{} ~{}",
        report.summary.classes_added, report.summary.classes_removed, report.summary.classes_changed);
    eprintln!("  Methods: +{} -{}",
        report.summary.methods_added, report.summary.methods_removed);
    eprintln!("  Events: +{} -{} ~{}",
        report.summary.events_added, report.summary.events_removed, report.summary.events_changed);

    output::save_diff_json(&report, output)?;
    eprintln!("Diff report saved to {:?}", output);

    if let Some(rules_path) = rules {
        let deprecation_rules = diff::generate_deprecation_rules(&report);
        output::save_deprecation_rules(&deprecation_rules, rules_path)?;
        eprintln!("Generated {} deprecation rules -> {:?}", deprecation_rules.len(), rules_path);
    }

    if let Some(md_path) = markdown {
        output::generate_diff_markdown(&report, md_path)?;
        eprintln!("Markdown diff saved to {:?}", md_path);
    }

    Ok(())
}

fn cmd_docs(snapshot_path: &PathBuf, output: &PathBuf) -> Result<()> {
    let snapshot = output::load_snapshot_json(snapshot_path)?;
    eprintln!("Generating docs for {} ({} Java, {} Lua, {} events)...",
        snapshot.version, snapshot.stats.java_class_count,
        snapshot.stats.lua_class_count, snapshot.stats.event_count);
    output::generate_markdown_docs(&snapshot, output)?;
    eprintln!("Docs saved to {:?}", output);
    Ok(())
}

fn cmd_stats(snapshot_path: &PathBuf) -> Result<()> {
    let snapshot = output::load_snapshot_json(snapshot_path)?;
    println!("API Snapshot: {}", snapshot.version);
    println!("SVN Revision: {}", snapshot.svn_revision.unwrap_or(0));
    println!();
    print_snapshot_stats(&snapshot);

    // Top classes by method count
    println!("\nTop 20 Java classes by method count:");
    let mut java_by_methods: Vec<(&str, usize)> = snapshot.java_classes.iter()
        .map(|(name, cls)| (name.as_str(), cls.methods.len()))
        .collect();
    java_by_methods.sort_by(|a, b| b.1.cmp(&a.1));
    for (name, count) in java_by_methods.iter().take(20) {
        println!("  {:40} {:>4} methods", name, count);
    }

    println!("\nTop 20 Lua classes by method count:");
    let mut lua_by_methods: Vec<(&str, usize)> = snapshot.lua_classes.iter()
        .map(|(name, cls)| (name.as_str(), cls.methods.len()))
        .collect();
    lua_by_methods.sort_by(|a, b| b.1.cmp(&a.1));
    for (name, count) in lua_by_methods.iter().take(20) {
        println!("  {:40} {:>4} methods", name, count);
    }

    Ok(())
}

fn cmd_changelog(diff_path: &PathBuf) -> Result<()> {
    let content = std::fs::read_to_string(diff_path)?;
    let report: DiffReport = serde_json::from_str(&content)?;
    print_changelog(&report);
    Ok(())
}

fn print_changelog(report: &DiffReport) {
    println!("# API Changelog: {} -> {}", report.from_version, report.to_version);
    println!();

    // ── Breaking Changes ──────────────────────────────────────────────────────
    let has_breaking = !report.classes.removed.is_empty()
        || report.classes.changed.iter().any(|c| !c.removed_methods.is_empty())
        || !report.events.removed.is_empty();

    if has_breaking {
        println!("## Breaking Changes");
        println!();

        // Removed classes
        if !report.classes.removed.is_empty() {
            println!("### Removed Classes");
            println!();
            for cls in &report.classes.removed {
                println!("- `{}` ({}) — {} methods removed",
                    cls.name, cls.kind, cls.removed_methods.len());
            }
            println!();
        }

        // Removed methods from changed classes
        let classes_with_removals: Vec<&ClassDiff> = report.classes.changed.iter()
            .filter(|c| !c.removed_methods.is_empty())
            .collect();
        if !classes_with_removals.is_empty() {
            println!("### Removed Methods");
            println!();
            for cls in classes_with_removals {
                for method in &cls.removed_methods {
                    println!("- `{}:{}` removed", cls.name, method);
                }
            }
            println!();
        }

        // Removed events
        if !report.events.removed.is_empty() {
            println!("### Removed Events");
            println!();
            for ev in &report.events.removed {
                println!("- `Events.{}`", ev.name);
            }
            println!();
        }
    }

    // ── New Features ──────────────────────────────────────────────────────────
    let has_new = !report.classes.added.is_empty()
        || report.classes.changed.iter().any(|c| !c.added_methods.is_empty())
        || !report.events.added.is_empty();

    if has_new {
        println!("## New Features");
        println!();

        // Added classes
        if !report.classes.added.is_empty() {
            println!("### New Classes");
            println!();
            for cls in &report.classes.added {
                println!("- `{}` ({}) — {} methods",
                    cls.name, cls.kind, cls.added_methods.len());
            }
            println!();
        }

        // Added methods to existing classes
        let classes_with_additions: Vec<&ClassDiff> = report.classes.changed.iter()
            .filter(|c| !c.added_methods.is_empty())
            .collect();
        if !classes_with_additions.is_empty() {
            println!("### New Methods");
            println!();
            for cls in classes_with_additions {
                for method in &cls.added_methods {
                    println!("- `{}:{}` added", cls.name, method);
                }
            }
            println!();
        }

        // New events
        if !report.events.added.is_empty() {
            println!("### New Events");
            println!();
            for ev in &report.events.added {
                println!("- `Events.{}`", ev.name);
            }
            println!();
        }
    }

    // ── Changed ───────────────────────────────────────────────────────────────
    let has_changed = report.classes.changed.iter().any(|c| !c.changed_methods.is_empty())
        || !report.events.changed.is_empty();

    if has_changed {
        println!("## Changed");
        println!();

        // Changed method signatures
        let classes_with_changes: Vec<&ClassDiff> = report.classes.changed.iter()
            .filter(|c| !c.changed_methods.is_empty())
            .collect();
        if !classes_with_changes.is_empty() {
            println!("### Changed Method Signatures");
            println!();
            for cls in classes_with_changes {
                for md in &cls.changed_methods {
                    println!("- `{}:{}` — {}", cls.name, md.name, md.change);
                }
            }
            println!();
        }

        // Changed events
        if !report.events.changed.is_empty() {
            println!("### Changed Events");
            println!();
            for ev in &report.events.changed {
                println!("- `Events.{}` — {}", ev.name, ev.change);
            }
            println!();
        }
    }

    if !has_breaking && !has_new && !has_changed {
        println!("No API changes detected.");
        println!();
    }

    // Summary
    println!("---");
    println!("*Classes: +{} -{} ~{} | Methods: +{} -{} | Events: +{} -{} ~{}*",
        report.summary.classes_added, report.summary.classes_removed, report.summary.classes_changed,
        report.summary.methods_added, report.summary.methods_removed,
        report.summary.events_added, report.summary.events_removed, report.summary.events_changed);
}

// === Helpers ===

fn build_snapshot_from_umbrella(data: umbrella_parser::UmbrellaData, version: &str) -> ApiSnapshot {
    let java_method_count: usize = data.java_classes.values().map(|c| c.methods.len()).sum();
    let lua_method_count: usize = data.lua_classes.values().map(|c| c.methods.len()).sum();

    ApiSnapshot {
        version: version.to_string(),
        svn_revision: None,
        stats: SnapshotStats {
            java_class_count: data.java_classes.len(),
            lua_class_count: data.lua_classes.len(),
            event_count: data.events.len(),
            java_method_count,
            lua_method_count,
            global_function_count: data.global_functions.len(),
        },
        java_classes: data.java_classes,
        lua_classes: data.lua_classes,
        events: data.events,
        global_functions: data.global_functions,
    }
}

fn build_snapshot_from_game_lua(data: game_lua_scanner::GameLuaData, version: &str) -> ApiSnapshot {
    let lua_method_count: usize = data.lua_classes.values().map(|c| c.methods.len()).sum();

    ApiSnapshot {
        version: version.to_string(),
        svn_revision: None,
        stats: SnapshotStats {
            java_class_count: 0,
            lua_class_count: data.lua_classes.len(),
            event_count: 0,
            java_method_count: 0,
            lua_method_count,
            global_function_count: data.global_functions.len(),
        },
        java_classes: IndexMap::new(),
        lua_classes: data.lua_classes,
        events: Vec::new(),
        global_functions: data.global_functions,
    }
}

fn merge_all_sources(
    umb: umbrella_parser::UmbrellaData,
    game: game_lua_scanner::GameLuaData,
    java: Option<java_parser::JavaData>,
    version: &str,
    svn: Option<u32>,
) -> ApiSnapshot {
    let mut java_classes = umb.java_classes;
    let mut lua_classes = umb.lua_classes;
    let events = umb.events;
    let mut global_functions = umb.global_functions;

    // Merge game Lua classes into umbrella data
    for (name, game_cls) in game.lua_classes {
        lua_classes.entry(name)
            .and_modify(|existing| {
                // Merge methods from game code
                for m in &game_cls.methods {
                    if !existing.methods.iter().any(|em| em.name == m.name) {
                        existing.methods.push(m.clone());
                    }
                }
                existing.source = "both".to_string();
                if existing.source_file.is_none() {
                    existing.source_file = game_cls.source_file.clone();
                }
            })
            .or_insert(game_cls);
    }

    // Merge global functions
    for gf in game.global_functions {
        if !global_functions.iter().any(|f| f.name == gf.name) {
            global_functions.push(gf);
        }
    }

    // Merge Java bytecode data
    if let Some(java_data) = java {
        for (_simple_name, java_info) in java_data.classes {
            if java_classes.contains_key(&java_info.simple_name) {
                // Class already exists from Umbrella — update metadata only
                if let Some(existing) = java_classes.get_mut(&java_info.simple_name) {
                    existing.source = "both".to_string();
                    existing.lua_exposed = existing.lua_exposed || java_info.has_lua_annotations;
                    // Populate fields from bytecode if Umbrella had none
                    if existing.fields.is_empty() && !java_info.fields.is_empty() {
                        existing.fields = java_info.fields.iter()
                            .filter(|f| f.is_public)
                            .map(|f| Field {
                                name: f.name.clone(),
                                field_type: java_parser::field_descriptor_to_lua_type(&f.descriptor),
                                description: None,
                            })
                            .collect();
                    }
                }
            } else if java_info.has_lua_annotations {
                // Only insert bytecode-only classes that have Lua annotations
                java_classes.insert(java_info.simple_name.clone(), JavaClass {
                    qualified_name: java_info.qualified_name.clone(),
                    simple_name: java_info.simple_name.clone(),
                    parent: java_info.parent.clone(),
                    interfaces: java_info.interfaces.clone(),
                    methods: java_info.methods.iter().map(|m| {
                        let (params, returns) = java_parser::java_descriptor_to_lua_types(&m.descriptor);
                        Method {
                            name: m.name.clone(),
                            params: params.iter().enumerate().map(|(i, t)| Param {
                                name: m.param_names.get(i)
                                    .cloned()
                                    .unwrap_or_else(|| format!("arg{}", i)),
                                param_type: t.clone(),
                            }).collect(),
                            returns,
                            description: m.description.clone(),
                            overload_index: 0,
                            annotations: {
                                let mut a = Vec::new();
                                if m.is_lua_method { a.push("LuaMethod".to_string()); }
                                if m.is_lua_constructor { a.push("LuaConstructor".to_string()); }
                                a
                            },
                        }
                    }).collect(),
                    fields: java_info.fields.iter()
                        .filter(|f| f.is_public)
                        .map(|f| Field {
                            name: f.name.clone(),
                            field_type: java_parser::field_descriptor_to_lua_type(&f.descriptor),
                            description: None,
                        })
                        .collect(),
                    lua_exposed: true,
                    source: "bytecode".to_string(),
                });
            }
        }
    }

    let java_method_count: usize = java_classes.values().map(|c| c.methods.len()).sum();
    let lua_method_count: usize = lua_classes.values().map(|c| c.methods.len()).sum();

    ApiSnapshot {
        version: version.to_string(),
        svn_revision: svn,
        stats: SnapshotStats {
            java_class_count: java_classes.len(),
            lua_class_count: lua_classes.len(),
            event_count: events.len(),
            java_method_count,
            lua_method_count,
            global_function_count: global_functions.len(),
        },
        java_classes,
        lua_classes,
        events,
        global_functions,
    }
}

fn print_snapshot_stats(snap: &ApiSnapshot) {
    eprintln!("=== Snapshot Stats ===");
    eprintln!("  Java classes:     {}", snap.stats.java_class_count);
    eprintln!("  Java methods:     {}", snap.stats.java_method_count);
    eprintln!("  Lua classes:      {}", snap.stats.lua_class_count);
    eprintln!("  Lua methods:      {}", snap.stats.lua_method_count);
    eprintln!("  Events:           {}", snap.stats.event_count);
    eprintln!("  Global functions: {}", snap.stats.global_function_count);
}

#[derive(serde::Serialize)]
struct JavaClassesSummary {
    total_classes: usize,
    pz_classes: usize,
    lua_annotated: usize,
    classes: Vec<JavaClassSummary>,
}

#[derive(serde::Serialize)]
struct JavaClassSummary {
    qualified_name: String,
    simple_name: String,
    parent: Option<String>,
    has_lua_annotations: bool,
    method_count: usize,
    lua_method_count: usize,
}
