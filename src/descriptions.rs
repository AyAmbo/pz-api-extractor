//! Heuristic description generator for PZ API methods.
//!
//! Generates human-readable descriptions for API methods based on naming
//! conventions common in the Project Zomboid codebase.

use crate::types::{ApiSnapshot, Param};

/// Humanize a camelCase or PascalCase identifier into lowercase words.
///
/// Examples:
/// - "getSpecificPlayer" → "specific player"
/// - "isRunning" → "running"
/// - "OnPlayerDeath" → "player death"
/// - "doWalkTo" → "do walk to"
fn humanize(name: &str) -> String {
    if name.is_empty() {
        return String::new();
    }

    let mut words: Vec<String> = Vec::new();
    let mut current = String::new();

    for ch in name.chars() {
        if ch.is_uppercase() && !current.is_empty() {
            words.push(current.to_lowercase());
            current = String::new();
        }
        current.push(ch);
    }
    if !current.is_empty() {
        words.push(current.to_lowercase());
    }

    words.join(" ")
}

/// Strip a prefix from a method name and humanize the remainder.
/// Returns the humanized suffix, or the whole humanized name if the suffix is empty.
fn humanize_suffix(method_name: &str, prefix_len: usize) -> String {
    let suffix = &method_name[prefix_len..];
    if suffix.is_empty() {
        humanize(method_name)
    } else {
        humanize(suffix)
    }
}

/// Build a constructor description with parameter hints.
fn constructor_desc(class_name: &str, params: &[Param]) -> String {
    if params.is_empty() {
        return format!("Creates a new {} instance.", class_name);
    }

    // Check for common coordinate patterns
    let param_names: Vec<&str> = params.iter().map(|p| p.name.as_str()).collect();
    let has_xy = param_names.windows(2).any(|w| w[0] == "x" && w[1] == "y");

    if has_xy {
        // Find what comes after x, y
        let xy_pos = param_names.windows(2)
            .position(|w| w[0] == "x" && w[1] == "y")
            .unwrap_or(0);
        let remaining: Vec<&str> = param_names[xy_pos + 2..].to_vec();
        if remaining.is_empty() {
            return format!("Creates a new {} at (x, y).", class_name);
        } else {
            let rest = remaining.join(", ");
            return format!("Creates a new {} at (x, y) with given {}.", class_name, rest);
        }
    }

    // Generic fallback with param list
    let plist: Vec<String> = params.iter()
        .map(|p| format!("{}: {}", p.name, p.param_type))
        .collect();
    format!("Creates a new {} instance ({}).", class_name, plist.join(", "))
}

/// Generate a heuristic description for a PZ API method based on its name,
/// class context, parameters, and return types.
///
/// Returns `None` when no heuristic applies (i.e. the name is unrecognised).
pub fn generate_description(
    class_name: &str,
    method_name: &str,
    params: &[Param],
    returns: &[String],
) -> Option<String> {
    // Exact matches first
    match method_name {
        "new" => {
            return Some(constructor_desc(class_name, params));
        }
        "initialise" | "initialize" => {
            return Some(format!("Initializes this {}.", class_name));
        }
        "close" => {
            return Some(format!("Closes this {}.", class_name));
        }
        "derive" => {
            let type_hint = params.first()
                .map(|p| p.name.as_str())
                .unwrap_or("type");
            return Some(format!("Creates a derived class of type {}.", type_hint));
        }
        "prerender" => {
            return Some("Called before rendering.".to_string());
        }
        _ => {}
    }

    let lower = method_name.to_lowercase();

    // Getters: get*
    if let Some(stripped) = method_name.strip_prefix("get").filter(|s| {
        s.is_empty() || s.chars().next().map(|c| c.is_uppercase() || c == '_').unwrap_or(false)
    }) {
        if stripped.is_empty() {
            return None;
        }
        let suffix = humanize(stripped);
        // Special-case coordinate getters
        if suffix == "x" {
            return Some("Returns the X coordinate.".to_string());
        }
        if suffix == "y" {
            return Some("Returns the Y coordinate.".to_string());
        }
        if suffix == "z" {
            return Some("Returns the Z coordinate.".to_string());
        }
        // Check if return type implies "the value"
        let is_scalar = returns.iter().any(|r| r == "number" || r == "boolean" || r == "string");
        if is_scalar && (suffix.ends_with("health") || suffix.ends_with("value") || suffix.len() <= 10) {
            return Some(format!("Returns the {} value.", suffix));
        }
        return Some(format!("Returns the {} of this {}.", suffix, class_name));
    }

    // Setters: set*
    if let Some(stripped) = method_name.strip_prefix("set").filter(|s| {
        s.is_empty() || s.chars().next().map(|c| c.is_uppercase() || c == '_').unwrap_or(false)
    }) {
        if stripped.is_empty() {
            return None;
        }
        let suffix = humanize(stripped);
        // Check if it's a simple value setter
        let is_simple_value = suffix.len() <= 15 || suffix.ends_with("health") || suffix.ends_with("value");
        if is_simple_value {
            return Some(format!("Sets the {} value.", suffix));
        }
        return Some(format!("Sets the {}.", suffix));
    }

    // Boolean checks: is*, has*, can*
    if let Some(stripped) = method_name.strip_prefix("is").filter(|s| {
        s.is_empty() || s.chars().next().map(|c| c.is_uppercase() || c == '_').unwrap_or(false)
    }) {
        if stripped.is_empty() {
            return None;
        }
        let suffix = humanize(stripped);
        return Some(format!("Returns whether this {} is {}.", class_name, suffix));
    }

    if let Some(stripped) = method_name.strip_prefix("has").filter(|s| {
        s.is_empty() || s.chars().next().map(|c| c.is_uppercase() || c == '_').unwrap_or(false)
    }) {
        if stripped.is_empty() {
            return None;
        }
        let suffix = humanize(stripped);
        return Some(format!("Returns whether this {} has {}.", class_name, suffix));
    }

    if let Some(stripped) = method_name.strip_prefix("can").filter(|s| {
        s.is_empty() || s.chars().next().map(|c| c.is_uppercase() || c == '_').unwrap_or(false)
    }) {
        if stripped.is_empty() {
            return None;
        }
        let suffix = humanize(stripped);
        // If there are params, mention the first one
        if let Some(first_param) = params.first() {
            return Some(format!(
                "Returns whether this {} can {} the {}.",
                class_name, suffix, first_param.name
            ));
        }
        return Some(format!("Returns whether this {} can {}.", class_name, suffix));
    }

    // Event handlers: on* / On*
    if lower.starts_with("on") && method_name.len() > 2 {
        let stripped = &method_name[2..];
        if stripped.chars().next().map(|c| c.is_uppercase()).unwrap_or(false) {
            let suffix = humanize(stripped);
            // Check for "Player" pattern to use article "a"
            if suffix.contains(' ') {
                return Some(format!("Called when a {} occurs.", suffix));
            }
            return Some(format!("Called when {} occurs.", suffix));
        }
    }

    // Action verbs
    if let Some(suffix) = strip_verb_prefix(method_name, "add") {
        return Some(format!("Adds {}.", suffix));
    }
    if let Some(suffix) = strip_verb_prefix(method_name, "remove") {
        return Some(format!("Removes {}.", suffix));
    }
    if let Some(suffix) = strip_verb_prefix(method_name, "create") {
        return Some(format!("Creates {}.", suffix));
    }
    if let Some(suffix) = strip_verb_prefix(method_name, "delete") {
        return Some(format!("Deletes {}.", suffix));
    }
    if let Some(suffix) = strip_verb_prefix(method_name, "update") {
        return Some(format!("Updates {}.", suffix));
    }
    if let Some(suffix) = strip_verb_prefix(method_name, "clear") {
        return Some(format!("Clears {}.", suffix));
    }
    if let Some(suffix) = strip_verb_prefix(method_name, "reset") {
        return Some(format!("Resets {}.", suffix));
    }
    if let Some(suffix) = strip_verb_prefix(method_name, "save") {
        return Some(format!("Saves {}.", suffix));
    }
    if let Some(suffix) = strip_verb_prefix(method_name, "load") {
        return Some(format!("Loads {}.", suffix));
    }
    if let Some(suffix) = strip_verb_prefix(method_name, "find") {
        return Some(format!("Finds {}.", suffix));
    }
    if let Some(suffix) = strip_verb_prefix(method_name, "apply") {
        return Some(format!("Applies {}.", suffix));
    }

    // PZ-specific patterns
    if let Some(suffix) = strip_verb_prefix(method_name, "doWalkTo") {
        return Some(format!("Makes this character walk to {}.", suffix));
    }
    if lower.starts_with("dowalkto") {
        let suffix = humanize_suffix(method_name, 9.min(method_name.len()));
        return Some(format!("Makes this character walk to {}.", suffix));
    }

    if let Some(suffix) = strip_verb_prefix(method_name, "doAttack") {
        return Some(format!("Performs an attack {}.", suffix));
    }
    if lower.starts_with("doattack") {
        let suffix = humanize_suffix(method_name, 8.min(method_name.len()));
        return Some(format!("Performs an attack {}.", suffix));
    }

    // render* / draw*
    if let Some(suffix) = strip_verb_prefix(method_name, "render") {
        return Some(format!("Renders {}.", suffix));
    }
    if lower == "render" {
        return Some(format!("Renders this {}.", class_name));
    }

    if let Some(suffix) = strip_verb_prefix(method_name, "draw") {
        return Some(format!("Renders {}.", suffix));
    }
    if lower == "draw" {
        return Some(format!("Renders this {}.", class_name));
    }

    // More action verbs
    for (prefix, verb) in &[
        ("check", "Checks"), ("validate", "Validates"), ("process", "Processes"),
        ("init", "Initializes"), ("start", "Starts"), ("stop", "Stops"),
        ("enable", "Enables"), ("disable", "Disables"), ("toggle", "Toggles"),
        ("show", "Shows"), ("hide", "Hides"), ("open", "Opens"),
        ("close", "Closes"), ("attach", "Attaches"), ("detach", "Detaches"),
        ("connect", "Connects"), ("disconnect", "Disconnects"),
        ("send", "Sends"), ("receive", "Receives"),
        ("read", "Reads"), ("write", "Writes"),
        ("begin", "Begins"), ("end", "Ends"), ("finish", "Finishes"),
        ("cancel", "Cancels"), ("abort", "Aborts"),
        ("play", "Plays"), ("pause", "Pauses"), ("resume", "Resumes"),
        ("damage", "Applies damage to"), ("heal", "Heals"),
        ("equip", "Equips"), ("unequip", "Unequips"),
        ("consume", "Consumes"), ("use", "Uses"),
        ("drop", "Drops"), ("pick", "Picks up"),
        ("push", "Pushes"), ("pull", "Pulls"),
        ("activate", "Activates"), ("deactivate", "Deactivates"),
        ("register", "Registers"), ("unregister", "Unregisters"),
        ("trigger", "Triggers"), ("fire", "Fires"),
        ("transfer", "Transfers"), ("move", "Moves"),
        ("rotate", "Rotates"), ("scale", "Scales"),
        ("sync", "Synchronizes"), ("refresh", "Refreshes"),
        ("rebuild", "Rebuilds"), ("recalculate", "Recalculates"),
        ("notify", "Notifies"), ("broadcast", "Broadcasts"),
        ("spawn", "Spawns"), ("destroy", "Destroys"), ("kill", "Kills"),
        ("climb", "Climbs"), ("walk", "Walks"), ("run", "Runs"),
        ("craft", "Crafts"), ("build", "Builds"), ("repair", "Repairs"),
        ("cook", "Cooks"), ("eat", "Eats"), ("drink", "Drinks"),
        ("sleep", "Sleeps"), ("wake", "Wakes"),
        ("paint", "Paints"), ("fill", "Fills"), ("empty", "Empties"),
        ("lock", "Locks"), ("unlock", "Unlocks"),
        ("install", "Installs"), ("remove", "Removes"),
        ("replace", "Replaces"), ("swap", "Swaps"),
        ("merge", "Merges"), ("split", "Splits"),
        ("pack", "Packs"), ("unpack", "Unpacks"),
        ("mount", "Mounts"), ("unmount", "Unmounts"),
        ("wrap", "Wraps"), ("unwrap", "Unwraps"),
    ] {
        if let Some(suffix) = strip_verb_prefix(method_name, prefix) {
            return Some(format!("{} {}.", verb, suffix));
        }
        if lower == *prefix {
            return Some(format!("{} this {}.", verb, class_name));
        }
    }

    // PZ-specific compound patterns
    if lower.starts_with("do") && method_name.len() > 2 && method_name.chars().nth(2).map_or(false, |c| c.is_uppercase()) {
        let suffix = humanize(&method_name[2..]);
        return Some(format!("Performs {}.", suffix));
    }
    if lower.starts_with("try") && method_name.len() > 3 && method_name.chars().nth(3).map_or(false, |c| c.is_uppercase()) {
        let suffix = humanize(&method_name[3..]);
        return Some(format!("Attempts to {}.", suffix));
    }
    if lower.starts_with("should") && method_name.len() > 6 && method_name.chars().nth(6).map_or(false, |c| c.is_uppercase()) {
        let suffix = humanize(&method_name[6..]);
        return Some(format!("Returns whether this {} should {}.", class_name, suffix));
    }
    if lower.starts_with("will") && method_name.len() > 4 && method_name.chars().nth(4).map_or(false, |c| c.is_uppercase()) {
        let suffix = humanize(&method_name[4..]);
        return Some(format!("Returns whether this {} will {}.", class_name, suffix));
    }
    if lower.starts_with("need") && method_name.len() > 4 {
        let suffix = humanize(&method_name[4..]);
        return Some(format!("Returns whether {} is needed.", suffix));
    }
    if lower.starts_with("calculate") || lower.starts_with("calc") {
        let prefix_len = if lower.starts_with("calculate") { 9 } else { 4 };
        if method_name.len() > prefix_len {
            let suffix = humanize(&method_name[prefix_len..]);
            return Some(format!("Calculates {}.", suffix));
        }
    }
    if lower.starts_with("ensure") && method_name.len() > 6 {
        let suffix = humanize(&method_name[6..]);
        return Some(format!("Ensures {}.", suffix));
    }
    if lower.starts_with("to") && method_name.len() > 2 && method_name.chars().nth(2).map_or(false, |c| c.is_uppercase()) {
        let suffix = humanize(&method_name[2..]);
        return Some(format!("Converts to {}.", suffix));
    }

    // Catch-all fallback: humanize the method name
    // This ensures 100% coverage — quality varies but at least gives context
    let humanized = humanize(method_name);
    if humanized.len() > 2 {
        // Use return type to determine if it's a query or action
        let is_boolean = returns.iter().any(|r| r == "boolean");
        let is_void = returns.is_empty() || returns.iter().all(|r| r == "void");

        if is_boolean {
            Some(format!("Checks {}.", humanized))
        } else if is_void {
            // Capitalize first word as an imperative
            let first_upper = humanized.chars().next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_default() + &humanized[1..];
            Some(format!("{}.", first_upper))
        } else {
            Some(format!("Returns {}.", humanized))
        }
    } else {
        None
    }
}

/// Strip a verb prefix and return humanized suffix, or None if no match.
fn strip_verb_prefix(method_name: &str, prefix: &str) -> Option<String> {
    let method_lower = method_name.to_lowercase();
    let prefix_lower = prefix.to_lowercase();

    if !method_lower.starts_with(&prefix_lower) {
        return None;
    }

    let after = &method_name[prefix.len()..];

    // Must either be end-of-string or start with uppercase (to avoid "adds" matching "address")
    if after.is_empty() {
        return None; // bare verb — no suffix to describe
    }

    if !after.chars().next().map(|c| c.is_uppercase()).unwrap_or(false) {
        return None;
    }

    Some(humanize(after))
}

/// Apply heuristic descriptions to all undescribed methods in a snapshot.
///
/// Iterates all Java and Lua classes and for each method with `description: None`,
/// calls `generate_description` and sets the result.
pub fn fill_descriptions(snapshot: &mut ApiSnapshot) {
    for (class_name, class) in &mut snapshot.java_classes {
        let class_name = class_name.clone();
        for method in &mut class.methods {
            if method.description.is_none() {
                method.description = generate_description(
                    &class_name,
                    &method.name,
                    &method.params,
                    &method.returns,
                );
            }
        }
    }

    for (class_name, class) in &mut snapshot.lua_classes {
        let class_name = class_name.clone();
        for method in &mut class.methods {
            if method.description.is_none() {
                method.description = generate_description(
                    &class_name,
                    &method.name,
                    &method.params,
                    &method.returns,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Param;

    #[test]
    fn test_getter() {
        let desc = generate_description("IsoPlayer", "getHealth", &[], &["number".to_string()]);
        assert!(desc.unwrap().contains("health"));
    }

    #[test]
    fn test_setter() {
        let desc = generate_description(
            "IsoPlayer",
            "setHealth",
            &[Param { name: "val".into(), param_type: "number".into() }],
            &[],
        );
        assert!(desc.unwrap().contains("health"));
    }

    #[test]
    fn test_boolean() {
        let desc = generate_description(
            "IsoPlayer",
            "isRunning",
            &[],
            &["boolean".to_string()],
        );
        assert!(desc.unwrap().contains("running"));
    }

    #[test]
    fn test_constructor() {
        let desc = generate_description(
            "ISPanel",
            "new",
            &[
                Param { name: "x".into(), param_type: "number".into() },
                Param { name: "y".into(), param_type: "number".into() },
            ],
            &["ISPanel".to_string()],
        );
        assert!(desc.unwrap().contains("ISPanel"));
    }

    #[test]
    fn test_getter_coordinate_x() {
        let desc = generate_description("IsoObject", "getX", &[], &["number".to_string()]);
        assert_eq!(desc.unwrap(), "Returns the X coordinate.");
    }

    #[test]
    fn test_getter_player() {
        let desc = generate_description("IsoGameCharacter", "getPlayer", &[], &["IsoPlayer".to_string()]);
        assert!(desc.unwrap().contains("player"));
    }

    #[test]
    fn test_has_prefix() {
        let desc = generate_description("IsoObject", "hasKey", &[], &["boolean".to_string()]);
        assert!(desc.unwrap().contains("key"));
    }

    #[test]
    fn test_can_prefix_with_param() {
        let desc = generate_description(
            "IsoGameCharacter",
            "canSee",
            &[Param { name: "target".into(), param_type: "IsoGameCharacter".into() }],
            &["boolean".to_string()],
        );
        let d = desc.unwrap();
        assert!(d.contains("see") || d.contains("can"));
        assert!(d.contains("target"));
    }

    #[test]
    fn test_on_event() {
        let desc = generate_description("IsoPlayer", "onDeath", &[], &[]);
        let d = desc.unwrap();
        assert!(d.starts_with("Called when"));
        assert!(d.contains("death"));
    }

    #[test]
    fn test_on_event_pascal() {
        let desc = generate_description("Events", "OnPlayerDeath", &[
            Param { name: "player".into(), param_type: "IsoPlayer".into() }
        ], &[]);
        let d = desc.unwrap();
        assert!(d.starts_with("Called when"));
        assert!(d.contains("player") || d.contains("death"));
    }

    #[test]
    fn test_add_action() {
        let desc = generate_description("IsoObject", "addItem", &[
            Param { name: "item".into(), param_type: "InventoryItem".into() }
        ], &[]);
        assert!(desc.unwrap().contains("item"));
    }

    #[test]
    fn test_render() {
        let desc = generate_description("ISPanel", "renderBackground", &[], &[]);
        let d = desc.unwrap();
        assert!(d.contains("ender") || d.contains("background"));
    }

    #[test]
    fn test_initialise() {
        let desc = generate_description("ISPanel", "initialise", &[], &[]);
        assert!(desc.unwrap().contains("Initializes"));
    }

    #[test]
    fn test_close() {
        let desc = generate_description("ISPanel", "close", &[], &[]);
        assert!(desc.unwrap().contains("Closes"));
    }

    #[test]
    fn test_humanize() {
        assert_eq!(humanize("SpecificPlayer"), "specific player");
        assert_eq!(humanize("Running"), "running");
        assert_eq!(humanize("PlayerDeath"), "player death");
        assert_eq!(humanize("x"), "x");
    }

    #[test]
    fn test_constructor_no_params() {
        let desc = generate_description("ISPanel", "new", &[], &["ISPanel".to_string()]);
        let d = desc.unwrap();
        assert!(d.contains("ISPanel"));
        assert!(d.contains("Creates"));
    }

    #[test]
    fn test_constructor_with_width_height() {
        let desc = generate_description(
            "ISPanel",
            "new",
            &[
                Param { name: "x".into(), param_type: "number".into() },
                Param { name: "y".into(), param_type: "number".into() },
                Param { name: "width".into(), param_type: "number".into() },
                Param { name: "height".into(), param_type: "number".into() },
            ],
            &["ISPanel".to_string()],
        );
        let d = desc.unwrap();
        assert!(d.contains("ISPanel"));
        assert!(d.contains("x, y") || d.contains("(x, y)"));
        assert!(d.contains("width") || d.contains("height"));
    }

    #[test]
    fn test_unknown_gets_fallback() {
        let desc = generate_description("IsoPlayer", "frobnicateWidget", &[], &[]);
        assert!(desc.is_some());
        // Humanized — catch-all produces something
        let d = desc.unwrap();
        assert!(d.len() > 5);
    }

    #[test]
    fn test_short_name_returns_none() {
        // Very short names (1-2 chars) don't get fallback
        let desc = generate_description("Foo", "ab", &[], &[]);
        assert!(desc.is_none());
    }

    #[test]
    fn test_do_prefix() {
        let desc = generate_description("IsoPlayer", "doSwingAttack", &[], &[]);
        assert!(desc.unwrap().contains("swing attack"));
    }

    #[test]
    fn test_try_prefix() {
        let desc = generate_description("IsoPlayer", "tryClimb", &[], &[]);
        assert!(desc.unwrap().contains("climb"));
    }

    #[test]
    fn test_should_prefix() {
        let desc = generate_description("IsoPlayer", "shouldBeTurning", &[], &["boolean".to_string()]);
        assert!(desc.unwrap().contains("turning"));
    }
}
