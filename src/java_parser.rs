//! Parse Java class files from projectzomboid.jar to find Lua-exposed methods.
//!
//! Uses the `cafebabe` crate to read bytecode and extract:
//! - Annotations: @LuaMethod, @LuaConstructor, @Desc
//! - Method signatures for Lua-exposed classes
//! - Class hierarchy

use std::io::Read;
use std::path::Path;
use anyhow::Result;
use indexmap::IndexMap;
use cafebabe::attributes::AttributeData;
use cafebabe::descriptor::{FieldType, Ty};
use cafebabe::{FieldAccessFlags, MethodAccessFlags};

pub struct JavaData {
    pub classes: IndexMap<String, JavaClassInfo>,
    pub total_classes: usize,
    pub lua_exposed_count: usize,
}

pub struct JavaClassInfo {
    pub qualified_name: String,
    pub simple_name: String,
    pub parent: Option<String>,
    pub interfaces: Vec<String>,
    pub methods: Vec<JavaMethodInfo>,
    pub fields: Vec<JavaFieldInfo>,
    pub has_lua_annotations: bool,
}

pub struct JavaFieldInfo {
    pub name: String,
    pub descriptor: String,
    pub is_public: bool,
}

pub struct JavaMethodInfo {
    pub name: String,
    pub descriptor: String,
    pub is_lua_method: bool,
    pub is_lua_constructor: bool,
    pub description: Option<String>,
    /// Real parameter names extracted from LocalVariableTable or MethodParameters attribute.
    /// Empty if the class was compiled without debug info.
    pub param_names: Vec<String>,
}

/// Parse all classes from a JAR file.
pub fn parse_jar(jar_path: &Path) -> Result<JavaData> {
    let file = std::fs::File::open(jar_path)?;
    let mut archive = zip::ZipArchive::new(file)?;

    let mut data = JavaData {
        classes: IndexMap::new(),
        total_classes: 0,
        lua_exposed_count: 0,
    };

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name().to_string();

        if !name.ends_with(".class") {
            continue;
        }

        data.total_classes += 1;

        // Only parse zombie.* classes (PZ game classes) for efficiency
        if !name.starts_with("zombie/") {
            continue;
        }

        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes)?;

        if let Some(info) = parse_class_bytes(&bytes, &name) {
            if info.has_lua_annotations {
                data.lua_exposed_count += 1;
            }
            let simple = info.simple_name.clone();
            data.classes.insert(simple, info);
        }
    }

    Ok(data)
}

/// Parse a single .class file's bytecode.
fn parse_class_bytes(bytes: &[u8], file_name: &str) -> Option<JavaClassInfo> {
    let class = match cafebabe::parse_class(bytes) {
        Ok(c) => c,
        Err(_) => return None,
    };

    let qualified_name = file_name
        .trim_end_matches(".class")
        .replace('/', ".");

    let simple_name = class.this_class.rsplit('/').next()
        .unwrap_or(&class.this_class)
        .to_string();

    // Skip inner classes with $
    if simple_name.contains('$') {
        return None;
    }

    let parent = class.super_class.as_ref().map(|s| {
        s.rsplit('/').next().unwrap_or(s).to_string()
    });

    let interfaces: Vec<String> = class.interfaces.iter()
        .map(|s| s.rsplit('/').next().unwrap_or(s).to_string())
        .collect();

    let mut has_lua_annotations = false;
    let mut methods = Vec::new();
    let mut fields = Vec::new();

    // Extract fields from bytecode
    for field in &class.fields {
        let field_name = field.name.to_string();
        let field_descriptor = format!("{}", field.descriptor);
        let is_public = field.access_flags.contains(FieldAccessFlags::PUBLIC);

        fields.push(JavaFieldInfo {
            name: field_name,
            descriptor: field_descriptor,
            is_public,
        });
    }

    for method in &class.methods {
        let method_name = method.name.to_string();
        let descriptor = format!("{}", method.descriptor);

        // Skip synthetic methods
        if method_name.starts_with("lambda$") || method_name == "<clinit>" {
            continue;
        }

        let mut is_lua_method = false;
        let mut is_lua_constructor = false;
        let mut description = None;
        let mut param_names: Vec<String> = Vec::new();

        let is_static = method.access_flags.contains(MethodAccessFlags::STATIC);

        // Check method attributes for annotations, MethodParameters, and Code (for LocalVariableTable)
        for attr in &method.attributes {
            match &attr.data {
                AttributeData::RuntimeVisibleAnnotations(annotations)
                | AttributeData::RuntimeInvisibleAnnotations(annotations) => {
                    for ann in annotations {
                        let type_str = format!("{}", ann.type_descriptor);
                        if type_str.contains("LuaMethod") {
                            is_lua_method = true;
                            has_lua_annotations = true;
                        }
                        if type_str.contains("LuaConstructor") {
                            is_lua_constructor = true;
                            has_lua_annotations = true;
                        }
                        if type_str.contains("Desc") {
                            for elem in &ann.elements {
                                if elem.name == "value" {
                                    if let cafebabe::attributes::AnnotationElementValue::StringConstant(s) = &elem.value {
                                        description = Some(s.to_string());
                                    }
                                }
                            }
                            // Fall back if no string value was found
                            if description.is_none() {
                                description = Some("(see Java source)".to_string());
                            }
                        }
                    }
                }
                // MethodParameters attribute: directly provides parameter names (no `this` slot).
                // This is the most reliable source; present when compiled with -parameters flag.
                AttributeData::MethodParameters(params) => {
                    let names: Vec<String> = params.iter()
                        .filter_map(|p| p.name.as_ref().map(|n| n.to_string()))
                        .collect();
                    if !names.is_empty() {
                        param_names = names;
                    }
                }
                // Code attribute: contains inner attributes including LocalVariableTable
                AttributeData::Code(code_data) => {
                    // Only use LocalVariableTable if MethodParameters didn't give us names
                    if param_names.is_empty() {
                        for inner_attr in &code_data.attributes {
                            if let AttributeData::LocalVariableTable(lvt) = &inner_attr.data {
                                // LocalVariableTable entries with start_pc == 0 are parameters.
                                // For instance methods, index 0 is `this`; skip it.
                                // Entries are not guaranteed to be in order, so sort by index.
                                let mut param_entries: Vec<(u16, String)> = lvt.iter()
                                    .filter(|e| e.start_pc == 0)
                                    .filter(|e| {
                                        // Skip `this` for instance methods
                                        if !is_static && e.index == 0 {
                                            return false;
                                        }
                                        // Skip synthetic names
                                        let n = e.name.as_ref();
                                        n != "this" && !n.starts_with("this$")
                                    })
                                    .map(|e| (e.index, e.name.to_string()))
                                    .collect();
                                param_entries.sort_by_key(|(idx, _)| *idx);
                                let names: Vec<String> = param_entries.into_iter()
                                    .map(|(_, name)| name)
                                    .collect();
                                if !names.is_empty() {
                                    param_names = names;
                                }
                                break;
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        if method_name == "<init>" {
            is_lua_constructor = false;
        }

        methods.push(JavaMethodInfo {
            name: method_name,
            descriptor,
            is_lua_method,
            is_lua_constructor,
            description,
            param_names,
        });
    }

    // Check class-level annotations
    for attr in &class.attributes {
        match &attr.data {
            AttributeData::RuntimeVisibleAnnotations(annotations)
            | AttributeData::RuntimeInvisibleAnnotations(annotations) => {
                for ann in annotations {
                    let type_str = format!("{}", ann.type_descriptor);
                    if type_str.contains("Lua") || type_str.contains("Expose") {
                        has_lua_annotations = true;
                    }
                }
            }
            _ => {}
        }
    }

    Some(JavaClassInfo {
        qualified_name,
        simple_name,
        parent,
        interfaces,
        methods,
        fields,
        has_lua_annotations,
    })
}

/// Convert a cafebabe FieldType to a Lua-friendly type name.
#[allow(dead_code)]
fn field_type_to_lua(ft: &FieldType) -> String {
    match ft {
        FieldType::Ty(ty) => ty_to_lua(ty),
        FieldType::Array { ty, .. } => format!("{}[]", ty_to_lua(ty)),
    }
}

#[allow(dead_code)]
fn ty_to_lua(ty: &Ty) -> String {
    match ty {
        Ty::Base(base) => {
            let s = format!("{}", base);
            match s.as_str() {
                "boolean" | "Z" => "boolean".to_string(),
                "byte" | "B" | "short" | "S" | "int" | "I" | "long" | "J" | "char" | "C" => "integer".to_string(),
                "float" | "F" | "double" | "D" => "number".to_string(),
                other => other.to_string(),
            }
        }
        Ty::Object(class_path) => {
            let simple = class_path.rsplit('/').next().unwrap_or(class_path);
            match simple {
                "String" => "string".to_string(),
                "Integer" | "Long" | "Short" | "Byte" => "integer".to_string(),
                "Float" | "Double" => "number".to_string(),
                "Boolean" => "boolean".to_string(),
                "Object" => "any".to_string(),
                "ArrayList" | "List" => "ArrayList".to_string(),
                "HashMap" | "Map" => "HashMap".to_string(),
                other => other.to_string(),
            }
        }
    }
}

/// Convert Java method descriptor to Lua-friendly types.
pub fn java_descriptor_to_lua_types(descriptor: &str) -> (Vec<String>, Vec<String>) {
    // Try to parse via cafebabe's MethodDescriptor
    // Fallback to manual parsing
    let mut params = Vec::new();
    let mut returns = Vec::new();

    if let Some(paren_end) = descriptor.find(')') {
        let params_str = &descriptor[1..paren_end];
        let return_str = &descriptor[paren_end + 1..];

        let mut i = 0;
        let chars: Vec<char> = params_str.chars().collect();
        while i < chars.len() {
            let (t, skip) = parse_java_type_manual(&chars[i..]);
            params.push(t);
            i += skip;
        }

        if return_str != "V" {
            let chars: Vec<char> = return_str.chars().collect();
            let (t, _) = parse_java_type_manual(&chars);
            returns.push(t);
        }
    }

    (params, returns)
}

fn parse_java_type_manual(chars: &[char]) -> (String, usize) {
    if chars.is_empty() {
        return ("void".to_string(), 0);
    }
    match chars[0] {
        'Z' => ("boolean".to_string(), 1),
        'B' | 'S' | 'I' | 'J' | 'C' => ("integer".to_string(), 1),
        'F' | 'D' => ("number".to_string(), 1),
        'V' => ("void".to_string(), 1),
        '[' => {
            let (inner, skip) = parse_java_type_manual(&chars[1..]);
            (format!("{}[]", inner), 1 + skip)
        }
        'L' => {
            let end = chars.iter().position(|&c| c == ';').unwrap_or(chars.len() - 1);
            let class_path: String = chars[1..end].iter().collect();
            let simple = class_path.rsplit('/').next().unwrap_or(&class_path);
            let lua_type = match simple {
                "String" => "string",
                "Integer" | "Long" | "Short" | "Byte" => "integer",
                "Float" | "Double" => "number",
                "Boolean" => "boolean",
                "Object" => "any",
                other => other,
            };
            (lua_type.to_string(), end + 1)
        }
        _ => ("any".to_string(), 1),
    }
}

/// Convert a Java field descriptor string to a Lua-friendly type name.
/// Field descriptors are single types like "I", "Z", "Ljava/lang/String;", "[I" etc.
pub fn field_descriptor_to_lua_type(descriptor: &str) -> String {
    let chars: Vec<char> = descriptor.chars().collect();
    let (t, _) = parse_java_type_manual(&chars);
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_java_descriptor_to_lua() {
        let (params, returns) = java_descriptor_to_lua_types("(Ljava/lang/String;I)Z");
        assert_eq!(params, vec!["string", "integer"]);
        assert_eq!(returns, vec!["boolean"]);

        let (params, returns) = java_descriptor_to_lua_types("()V");
        assert!(params.is_empty());
        assert!(returns.is_empty());

        let (params, returns) = java_descriptor_to_lua_types("(FF)Lzombie/iso/IsoGridSquare;");
        assert_eq!(params, vec!["number", "number"]);
        assert_eq!(returns, vec!["IsoGridSquare"]);
    }

    /// Smoke test: parse the real PZ jar and verify that at least some methods have
    /// real parameter names (not just arg0/arg1) extracted from LocalVariableTable.
    #[test]
    #[ignore = "requires pz-game/projectzomboid.jar on disk"]
    fn test_param_names_from_real_jar() {
        let jar_path = std::path::Path::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../pz-game/projectzomboid.jar")
        );
        if !jar_path.exists() {
            eprintln!("Skipping: jar not found at {:?}", jar_path);
            return;
        }

        let data = parse_jar(jar_path).expect("parse_jar failed");

        // Collect all methods that have at least one named param (non-arg0 style)
        let named_count: usize = data.classes.values()
            .flat_map(|c| c.methods.iter())
            .filter(|m| m.param_names.iter().any(|n| !n.starts_with("arg")))
            .count();

        eprintln!(
            "Methods with real param names: {} / {}",
            named_count,
            data.classes.values().map(|c| c.methods.len()).sum::<usize>()
        );

        assert!(named_count > 0,
            "Expected at least some methods to have real parameter names from LocalVariableTable");
    }
}
