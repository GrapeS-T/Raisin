//! Compile-time reusable component definitions, `include`/`import` resolution, prop validation,
//! children `slot` substitution, and component-local `state {}` scoping.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::analyze::{fuzzy, text, KNOWN_RAISIN_UI_TAGS};
use crate::kdl::{KdlDocument, KdlNode, KdlValue};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PropType {
    String,
    Bool,
    Int,
    Float,
    Record,
    List,
    Object,
    Any,
}

impl PropType {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "string" | "str" => Ok(PropType::String),
            "bool" | "boolean" => Ok(PropType::Bool),
            "i32" | "int" | "i64" | "long" => Ok(PropType::Int),
            "f32" | "float" | "f64" | "double" => Ok(PropType::Float),
            "record" | "raisinrecord" => Ok(PropType::Record),
            "list" | "arraylist" => Ok(PropType::List),
            "object" | "bitmap" => Ok(PropType::Object),
            "any" | "value" | "raisinvalue" | "" => Ok(PropType::Any),
            other => Err(format!(
                "unknown prop type '{}' (expected String, bool, i32, f32, RaisinRecord, ArrayList, Object, or Any)",
                other
            )),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PropType::String => "String",
            PropType::Bool => "bool",
            PropType::Int => "i32",
            PropType::Float => "f32",
            PropType::Record => "RaisinRecord",
            PropType::List => "ArrayList",
            PropType::Object => "Object",
            PropType::Any => "Any",
        }
    }
}

#[derive(Clone, Debug)]
pub struct PropDecl {
    pub name: String,
    pub ty: PropType,
    pub default: Option<KdlValue>,
}

#[derive(Clone, Debug)]
pub struct ComponentDef {
    pub name: String,
    pub canon: String,
    pub snake: String,
    pub props: Vec<PropDecl>,
    pub local_state: Vec<(String, KdlValue, Option<PropType>)>,
    pub body: Vec<KdlNode>,
}

/// Canonical lookup key for component names: lowercase ASCII alphanumerics only.
/// Matches `MetricCard`, `metricCard`, `metric-card`, `metric_card`.
pub fn canon_name(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// `MetricCard` / `metric-card` -> `metric_card`.
pub fn snake_name(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_lower = false;
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() {
            if c.is_ascii_uppercase() && prev_lower && !out.is_empty() && !out.ends_with('_') {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
            prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        } else if !out.is_empty() && !out.ends_with('_') {
            out.push('_');
            prev_lower = false;
        }
    }
    out.trim_end_matches('_').to_string()
}

/// Parse `props="a:String, b:bool=false, grad:String=\"#1,#2\""`.
pub fn parse_props_spec(spec: &str, comp_name: &str) -> Result<Vec<PropDecl>, String> {
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let parts = split_top_level_commas(spec);
    for raw in parts {
        let item = raw.trim();
        if item.is_empty() {
            continue;
        }
        let (lhs, default_str) = split_first_unquoted(item, '=');
        let (name_raw, ty_raw) = match lhs.find(':') {
            Some(idx) => (lhs[..idx].trim(), lhs[idx + 1..].trim()),
            None => (lhs.trim(), "Any"),
        };
        if name_raw.is_empty() || !name_raw.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            return Err(format!("component '{}': invalid prop name '{}'", comp_name, name_raw));
        }
        if !seen.insert(name_raw.to_string()) {
            return Err(format!("component '{}': duplicate prop '{}'", comp_name, name_raw));
        }
        let ty = PropType::parse(ty_raw)
            .map_err(|e| format!("component '{}', prop '{}': {}", comp_name, name_raw, e))?;
        let default = match default_str {
            Some(ds) => Some(parse_default_value(ds.trim(), ty).map_err(|e| {
                format!("component '{}', prop '{}': {}", comp_name, name_raw, e)
            })?),
            None => None,
        };
        out.push(PropDecl {
            name: name_raw.to_string(),
            ty,
            default,
        });
    }
    Ok(out)
}

fn split_top_level_commas(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut in_quote = false;
    let mut escape = false;
    for (i, ch) in s.char_indices() {
        if escape {
            escape = false;
            continue;
        }
        if ch == '\\' && in_quote {
            escape = true;
            continue;
        }
        if ch == '"' {
            in_quote = !in_quote;
            continue;
        }
        if ch == ',' && !in_quote {
            parts.push(&s[start..i]);
            start = i + 1;
        }
    }
    parts.push(&s[start..]);
    parts
}

fn split_first_unquoted(s: &str, needle: char) -> (&str, Option<&str>) {
    let mut in_quote = false;
    let mut escape = false;
    for (i, ch) in s.char_indices() {
        if escape {
            escape = false;
            continue;
        }
        if ch == '\\' && in_quote {
            escape = true;
            continue;
        }
        if ch == '"' {
            in_quote = !in_quote;
            continue;
        }
        if ch == needle && !in_quote {
            return (&s[..i], Some(&s[i + 1..]));
        }
    }
    (s, None)
}

fn unquote_default(s: &str) -> String {
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        let inner = &s[1..s.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('r') => out.push('\r'),
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        out
    } else {
        s.to_string()
    }
}

fn parse_default_value(s: &str, ty: PropType) -> Result<KdlValue, String> {
    if s == "#null" || s == "null" {
        return Ok(KdlValue::Null);
    }
    if s == "#true" || s == "true" {
        return Ok(KdlValue::Bool(true));
    }
    if s == "#false" || s == "false" {
        return Ok(KdlValue::Bool(false));
    }
    if s.starts_with('"') && s.ends_with('"') && s.len() >= 2 {
        return Ok(KdlValue::String(unquote_default(s)));
    }
    match ty {
        PropType::Bool => Err(format!("invalid bool default '{}'", s)),
        PropType::Int => s
            .parse::<i64>()
            .map(KdlValue::Int)
            .map_err(|_| format!("invalid i32 default '{}'", s)),
        PropType::Float => s
            .parse::<f64>()
            .map(KdlValue::Float)
            .map_err(|_| format!("invalid f32 default '{}'", s)),
        PropType::String => Ok(KdlValue::String(s.to_string())),
        _ => {
            if let Ok(n) = s.parse::<i64>() {
                Ok(KdlValue::Int(n))
            } else if let Ok(f) = s.parse::<f64>() {
                Ok(KdlValue::Float(f))
            } else {
                Ok(KdlValue::String(s.to_string()))
            }
        }
    }
}

pub fn extract_state_node(
    node: &KdlNode,
    out: &mut Vec<(String, KdlValue, Option<PropType>)>,
    label: &str,
) -> Result<(), String> {
    if node.args.len() >= 2 {
        out.push((text(&node.args[0]), node.args[1].clone(), None));
    }
    for (pk, pv) in &node.props {
        out.push((pk.clone(), pv.clone(), None));
    }
    for child in &node.children {
        if let Some(v) = child.args.first() {
            let explicit_ty = match child.prop_str("type") {
                Some(t) => Some(PropType::parse(t).map_err(|e| {
                    format!("KDL UI error in '{}': state '{}': {}", label, child.name, e)
                })?),
                None => None,
            };
            out.push((child.name.clone(), v.clone(), explicit_ty));
        }
    }
    Ok(())
}

/// Resolve `include`/`import` directives recursively and collect component definitions.
pub struct LoadedBundle {
    pub nodes: Vec<KdlNode>,
    pub components: BTreeMap<String, ComponentDef>,
    pub included_sources: Vec<(String, String)>,
}

pub fn load_with_includes(
    doc: &KdlDocument,
    base_dir: Option<&Path>,
    label: &str,
) -> Result<LoadedBundle, String> {
    let mut visited: HashSet<PathBuf> = HashSet::new();
    let mut included_sources: Vec<(String, String)> = Vec::new();
    let mut components: BTreeMap<String, ComponentDef> = BTreeMap::new();
    let mut out_nodes: Vec<KdlNode> = Vec::new();

    collect_nodes(
        &doc.nodes,
        base_dir,
        label,
        &mut visited,
        &mut included_sources,
        &mut components,
        &mut out_nodes,
    )?;

    Ok(LoadedBundle {
        nodes: out_nodes,
        components,
        included_sources,
    })
}

fn collect_nodes(
    nodes: &[KdlNode],
    base_dir: Option<&Path>,
    label: &str,
    visited: &mut HashSet<PathBuf>,
    included_sources: &mut Vec<(String, String)>,
    components: &mut BTreeMap<String, ComponentDef>,
    out_nodes: &mut Vec<KdlNode>,
) -> Result<(), String> {
    for node in nodes {
        let lower = node.name.to_ascii_lowercase();
        if lower == "include" || lower == "import" {
            let rel = node
                .arg_str(0)
                .ok_or_else(|| format!("KDL UI error in '{}': '{}' requires a file path argument", label, node.name))?;
            let base = base_dir.ok_or_else(|| {
                format!(
                    "KDL UI error in '{}': cannot resolve {} \"{}\" without a base directory",
                    label, node.name, rel
                )
            })?;
            let path = base.join(rel);
            let canon = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if !visited.insert(canon) {
                continue;
            }
            let src = fs::read_to_string(&path).map_err(|e| {
                format!(
                    "KDL UI error in '{}': cannot read included file '{}': {}",
                    label,
                    path.display(),
                    e
                )
            })?;
            included_sources.push((rel.to_string(), src.clone()));
            let sub_doc = KdlDocument::parse(&src)
                .map_err(|e| format!("KDL parse error in '{}': {}", rel, e))?;
            collect_nodes(
                &sub_doc.nodes,
                path.parent(),
                rel,
                visited,
                included_sources,
                components,
                out_nodes,
            )?;
            continue;
        }
        if lower == "component" {
            let def = parse_component_def(node, label)?;
            if KNOWN_RAISIN_UI_TAGS.contains(&def.canon.as_str())
                || KNOWN_RAISIN_UI_TAGS.contains(&def.name.to_ascii_lowercase().as_str())
            {
                return Err(format!(
                    "KDL UI error in '{}': component '{}' collides with built-in Raisin UI tag",
                    label, def.name
                ));
            }
            if components.contains_key(&def.canon) {
                return Err(format!(
                    "KDL UI error in '{}': duplicate component definition '{}'",
                    label, def.name
                ));
            }
            components.insert(def.canon.clone(), def);
            continue;
        }
        out_nodes.push(node.clone());
    }
    Ok(())
}

fn parse_component_def(node: &KdlNode, label: &str) -> Result<ComponentDef, String> {
    let name = node
        .arg_str(0)
        .ok_or_else(|| format!("KDL UI error in '{}': component requires a name argument", label))?
        .trim()
        .to_string();
    if name.is_empty() {
        return Err(format!("KDL UI error in '{}': component name cannot be empty", label));
    }
    let props = match node.prop_str("props") {
        Some(spec) => parse_props_spec(spec, &name)
            .map_err(|e| format!("KDL UI error in '{}': {}", label, e))?,
        None => Vec::new(),
    };
    let mut local_state = Vec::new();
    let mut body = Vec::new();
    for child in &node.children {
        if child.name.eq_ignore_ascii_case("state") {
            extract_state_node(child, &mut local_state, label)?;
        } else {
            body.push(child.clone());
        }
    }
    if body.is_empty() {
        return Err(format!(
            "KDL UI error in '{}': component '{}' must have at least one body node",
            label, name
        ));
    }
    Ok(ComponentDef {
        canon: canon_name(&name),
        snake: snake_name(&name),
        name,
        props,
        local_state,
        body,
    })
}

pub struct ExpandCtx<'a> {
    pub label: &'a str,
    pub components: &'a BTreeMap<String, ComponentDef>,
    pub state_types: &'a mut HashMap<String, PropType>,
    pub state_entries: &'a mut Vec<(String, KdlValue)>,
    pub state_order_seen: &'a mut HashSet<String>,
    pub instance_counters: HashMap<String, usize>,
    pub active_stack: Vec<String>,
}

pub fn expand_nodes(nodes: &[KdlNode], ctx: &mut ExpandCtx) -> Result<Vec<KdlNode>, String> {
    let mut out = Vec::with_capacity(nodes.len());
    for node in nodes {
        out.extend(expand_one(node, ctx)?);
    }
    Ok(out)
}

fn expand_one(node: &KdlNode, ctx: &mut ExpandCtx) -> Result<Vec<KdlNode>, String> {
    let key = canon_name(&node.name);
    if let Some(def) = ctx.components.get(&key).cloned() {
        if ctx.active_stack.iter().any(|c| c == &def.canon) {
            return Err(format!(
                "KDL UI error in '{}': recursive component cycle involving '{}'",
                ctx.label, def.name
            ));
        }

        // Validate props
        let decl_names: Vec<&str> = def.props.iter().map(|p| p.name.as_str()).collect();
        let mut provided: HashMap<String, KdlValue> = HashMap::new();
        let mut scope_override: Option<String> = None;

        for (pk, pv) in &node.props {
            if pk == "scope" {
                scope_override = Some(text(pv));
                continue;
            }
            if !def.props.iter().any(|p| p.name == *pk) {
                let hint = fuzzy(pk, &decl_names);
                return Err(format!(
                    "KDL UI error in '{}': unknown prop '{}' on component '{}'{}",
                    ctx.label, pk, def.name, hint
                ));
            }
            provided.insert(pk.clone(), pv.clone());
        }

        let mut bindings: HashMap<String, KdlValue> = HashMap::new();
        for decl in &def.props {
            let val = match provided.get(&decl.name) {
                Some(v) => {
                    validate_prop_value(ctx.label, &def.name, decl, v, ctx.state_types)?;
                    v.clone()
                }
                None => match &decl.default {
                    Some(d) => d.clone(),
                    None => {
                        return Err(format!(
                            "KDL UI error in '{}': component '{}' is missing required prop '{}' ({})",
                            ctx.label,
                            def.name,
                            decl.name,
                            decl.ty.label()
                        ));
                    }
                },
            };
            bindings.insert(decl.name.clone(), val);
        }

        // Expand caller children first (in caller's scope)
        let caller_children = expand_nodes(&node.children, ctx)?;

        // Prepare scoped local state prefixing if component has local state
        let mut local_map: HashMap<String, String> = HashMap::new();
        if !def.local_state.is_empty() {
            let idx = ctx.instance_counters.entry(def.canon.clone()).or_insert(0);
            let inst = *idx;
            *idx += 1;
            let prefix = match scope_override {
                Some(s) if !s.is_empty() => format!("{}__", s),
                _ => format!("__{}_{}__", def.snake, inst),
            };
            for (k, v, explicit_ty) in &def.local_state {
                let scoped = format!("{}{}", prefix, k);
                local_map.insert(k.clone(), scoped.clone());
                if ctx.state_order_seen.insert(scoped.clone()) {
                    ctx.state_entries.push((scoped.clone(), v.clone()));
                }
                let ty = explicit_ty.unwrap_or_else(|| infer_literal_type(v));
                ctx.state_types.insert(scoped, ty);
            }
        }

        // Substitute props, local state prefixes, and children `slot` into template body
        let mut substituted = Vec::new();
        for bnode in &def.body {
            substituted.extend(subst_node(bnode, &bindings, &local_map, &caller_children));
        }

        // Recursively expand any nested components inside the template body
        ctx.active_stack.push(def.canon.clone());
        let expanded = expand_nodes(&substituted, ctx)?;
        ctx.active_stack.pop();
        return Ok(expanded);
    }

    // Regular node: recursively expand children
    let mut cloned = node.clone();
    if !node.children.is_empty() {
        cloned.children = expand_nodes(&node.children, ctx)?;
    }
    Ok(vec![cloned])
}

pub fn infer_literal_type(v: &KdlValue) -> PropType {
    match v {
        KdlValue::String(_) => PropType::String,
        KdlValue::Bool(_) => PropType::Bool,
        KdlValue::Int(_) => PropType::Int,
        KdlValue::Float(_) => PropType::Float,
        KdlValue::Null => PropType::Any,
    }
}

fn validate_prop_value(
    label: &str,
    comp_name: &str,
    decl: &PropDecl,
    val: &KdlValue,
    state_types: &HashMap<String, PropType>,
) -> Result<(), String> {
    if decl.ty == PropType::Any {
        return Ok(());
    }
    match val {
        KdlValue::Null => Ok(()),
        KdlValue::Bool(_) => {
            if decl.ty == PropType::Bool {
                Ok(())
            } else {
                Err(format!(
                    "KDL UI error in '{}': component '{}' prop '{}' expects {}, got bool",
                    label,
                    comp_name,
                    decl.name,
                    decl.ty.label()
                ))
            }
        }
        KdlValue::Int(_) => {
            if matches!(decl.ty, PropType::Int | PropType::Float) {
                Ok(())
            } else {
                Err(format!(
                    "KDL UI error in '{}': component '{}' prop '{}' expects {}, got i32",
                    label,
                    comp_name,
                    decl.name,
                    decl.ty.label()
                ))
            }
        }
        KdlValue::Float(_) => {
            if decl.ty == PropType::Float {
                Ok(())
            } else {
                Err(format!(
                    "KDL UI error in '{}': component '{}' prop '{}' expects {}, got f32",
                    label,
                    comp_name,
                    decl.name,
                    decl.ty.label()
                ))
            }
        }
        KdlValue::String(s) => {
            if let Some(slot) = s.strip_prefix('@') {
                if let Some(&st_ty) = state_types.get(slot) {
                    if st_ty != PropType::Any
                        && st_ty != decl.ty
                        && !(st_ty == PropType::Int && decl.ty == PropType::Float)
                    {
                        return Err(format!(
                            "KDL UI error in '{}': component '{}' prop '{}' expects {}, but slot '@{}' has type {}",
                            label,
                            comp_name,
                            decl.name,
                            decl.ty.label(),
                            slot,
                            st_ty.label()
                        ));
                    }
                }
                return Ok(());
            }
            if s.contains("${") || s.contains("\\(") {
                // Dynamic string interpolation is always valid for String; also allowed if caller binds dynamic expr
                if decl.ty == PropType::String {
                    return Ok(());
                }
                return Ok(());
            }
            if decl.ty == PropType::String {
                Ok(())
            } else {
                Err(format!(
                    "KDL UI error in '{}': component '{}' prop '{}' expects {}, got String \"{}\"",
                    label,
                    comp_name,
                    decl.name,
                    decl.ty.label(),
                    s
                ))
            }
        }
    }
}

fn is_children_slot_node(node: &KdlNode) -> bool {
    node.name.eq_ignore_ascii_case("slot")
        && node.args.is_empty()
        && node.prop_str("name").is_none()
}

fn subst_node(
    node: &KdlNode,
    bindings: &HashMap<String, KdlValue>,
    local_map: &HashMap<String, String>,
    caller_children: &[KdlNode],
) -> Vec<KdlNode> {
    if is_children_slot_node(node) {
        if !caller_children.is_empty() {
            return caller_children.to_vec();
        }
        // Fallback children inside `slot { ... }`
        let mut fallback = Vec::new();
        for c in &node.children {
            fallback.extend(subst_node(c, bindings, local_map, caller_children));
        }
        return fallback;
    }

    let tag = node.name.to_ascii_lowercase();
    let is_cond = matches!(tag.as_str(), "if" | "when" | "unless");
    let has_cmp_props = node.props.iter().any(|(k, _)| {
        matches!(k.as_str(), "eq" | "neq" | "gt" | "lt" | "gte" | "lte" | "not")
    });

    if is_cond && !has_cmp_props {
        let raw_cond = node
            .args
            .first()
            .map(text)
            .or_else(|| node.prop_str("slot").map(str::to_string))
            .unwrap_or_default();
        let cond_key = raw_cond
            .strip_prefix('@')
            .unwrap_or(&raw_cond)
            .trim();
        if let Some(bound) = bindings.get(cond_key) {
            let static_eval = match bound {
                KdlValue::Bool(b) => Some(*b),
                KdlValue::Null => Some(false),
                KdlValue::Int(n) => Some(*n != 0),
                KdlValue::Float(f) => Some(*f != 0.0),
                KdlValue::String(s) if s.is_empty() => Some(false),
                KdlValue::String(s) if !s.starts_with('@') && !s.contains("${") => {
                    // Could be a slot name string like "hasSub" or a literal value.
                    // Only treat explicit bool/empty as static; keep non-empty string as dynamic slot ref.
                    None
                }
                _ => None,
            };
            if let Some(mut val) = static_eval {
                if tag == "unless" {
                    val = !val;
                }
                if val {
                    let mut kids = Vec::new();
                    for c in &node.children {
                        kids.extend(subst_node(c, bindings, local_map, caller_children));
                    }
                    return kids;
                } else {
                    return Vec::new();
                }
            }
        }
    }

    let mut out = KdlNode::new(&node.name);

    // Substitute args
    for (idx, a) in node.args.iter().enumerate() {
        if idx == 0 && (is_cond || tag == "each" || tag == "for") {
            let raw = text(a);
            let replaced = subst_slot_name(&raw, bindings, local_map);
            out.args.push(KdlValue::String(replaced));
        } else {
            out.args.push(subst_value(a, bindings, local_map, false));
        }
    }

    // Substitute props
    for (pk, pv) in &node.props {
        let is_slot_prop = pk == "bind"
            || (is_cond && pk == "slot")
            || ((tag == "each" || tag == "for") && pk == "list");
        let is_event_prop = matches!(
            pk.as_str(),
            "onTap" | "emit" | "onChange" | "onLongTap" | "onSlide" | "onTab"
        );
        let next_v = if is_slot_prop {
            if let KdlValue::String(s) = pv {
                KdlValue::String(subst_slot_name(s, bindings, local_map))
            } else {
                subst_value(pv, bindings, local_map, false)
            }
        } else {
            subst_value(pv, bindings, local_map, is_event_prop)
        };
        // Skip empty optional event/id/key/bg/icon props if they came from an empty default
        // Wait: preserve explicit props unless they are empty event props from default=""
        if is_event_prop {
            if let KdlValue::String(s) = &next_v {
                if s.is_empty() {
                    continue;
                }
            }
        }
        out.props.push((pk.clone(), next_v));
    }

    // Substitute children
    for c in &node.children {
        out.children
            .extend(subst_node(c, bindings, local_map, caller_children));
    }

    vec![out]
}

fn subst_slot_name(
    raw: &str,
    bindings: &HashMap<String, KdlValue>,
    local_map: &HashMap<String, String>,
) -> String {
    let trimmed = raw.strip_prefix('@').unwrap_or(raw).trim();
    if let Some(bound) = bindings.get(trimmed) {
        let s = text(bound);
        return s.strip_prefix('@').unwrap_or(&s).to_string();
    }
    if let Some(scoped) = local_map.get(trimmed) {
        return scoped.clone();
    }
    if let Some(dot) = trimmed.find('.') {
        let root = &trimmed[..dot];
        let rest = &trimmed[dot..];
        if let Some(bound) = bindings.get(root) {
            let bs = text(bound);
            let br = bs.strip_prefix('@').unwrap_or(&bs);
            return format!("{}{}", br, rest);
        }
        if let Some(scoped) = local_map.get(root) {
            return format!("{}{}", scoped, rest);
        }
    }
    raw.to_string()
}

fn subst_value(
    v: &KdlValue,
    bindings: &HashMap<String, KdlValue>,
    local_map: &HashMap<String, String>,
    is_event_prop: bool,
) -> KdlValue {
    let KdlValue::String(s) = v else {
        return v.clone();
    };

    // Event action prefixes: `inc:slot`, `toggle:slot`
    if is_event_prop {
        if let Some(rest) = s.strip_prefix("inc:") {
            return KdlValue::String(format!("inc:{}", subst_slot_name(rest, bindings, local_map)));
        }
        if let Some(rest) = s.strip_prefix("toggle:") {
            return KdlValue::String(format!(
                "toggle:{}",
                subst_slot_name(rest, bindings, local_map)
            ));
        }
    }

    // Exact `@prop` or `@local` reference
    if let Some(rest) = s.strip_prefix('@') {
        if let Some(bound) = bindings.get(rest) {
            return bound.clone();
        }
        if let Some(scoped) = local_map.get(rest) {
            return KdlValue::String(format!("@{}", scoped));
        }
        if let Some(dot) = rest.find('.') {
            let root = &rest[..dot];
            let tail = &rest[dot..];
            if let Some(bound) = bindings.get(root) {
                let bs = text(bound);
                let br = bs.strip_prefix('@').unwrap_or(&bs);
                return KdlValue::String(format!("@{}{}", br, tail));
            }
            if let Some(scoped) = local_map.get(root) {
                return KdlValue::String(format!("@{}{}", scoped, tail));
            }
        }
        return v.clone();
    }

    // Exact `${prop}` when entire string is a single interpolation
    if s.starts_with("${") && s.ends_with('}') && !s[2..s.len() - 1].contains('}') {
        let expr = s[2..s.len() - 1].trim();
        if let Some(bound) = bindings.get(expr) {
            return bound.clone();
        }
        if let Some(scoped) = local_map.get(expr) {
            return KdlValue::String(format!("${{{}}}", scoped));
        }
    }

    // General string interpolation replacement for `${...}` and `\(...\)`
    if !s.contains("${") && !s.contains("\\(") {
        return v.clone();
    }

    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'$' && bytes[i + 1] == b'{' {
            if let Some(rel) = s[i + 2..].find('}') {
                let expr = s[i + 2..i + 2 + rel].trim();
                out.push_str(&subst_interp_expr(expr, bindings, local_map));
                i += 2 + rel + 1;
                continue;
            }
        } else if i + 1 < bytes.len() && bytes[i] == b'\\' && bytes[i + 1] == b'(' {
            if let Some(rel) = s[i + 2..].find(')') {
                let expr = s[i + 2..i + 2 + rel].trim();
                out.push_str(&subst_interp_expr(expr, bindings, local_map));
                i += 2 + rel + 1;
                continue;
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    KdlValue::String(out)
}

fn subst_interp_expr(
    expr: &str,
    bindings: &HashMap<String, KdlValue>,
    local_map: &HashMap<String, String>,
) -> String {
    if let Some(bound) = bindings.get(expr) {
        return match bound {
            KdlValue::String(bs) => {
                if let Some(slot) = bs.strip_prefix('@') {
                    format!("${{{}}}", slot)
                } else {
                    bs.clone()
                }
            }
            other => text(other),
        };
    }
    if let Some(scoped) = local_map.get(expr) {
        return format!("${{{}}}", scoped);
    }
    if let Some(dot) = expr.find('.') {
        let root = &expr[..dot];
        let tail = &expr[dot..];
        if let Some(bound) = bindings.get(root) {
            let bs = text(bound);
            let br = bs.strip_prefix('@').unwrap_or(&bs);
            return format!("${{{}{}}}", br, tail);
        }
        if let Some(scoped) = local_map.get(root) {
            return format!("${{{}{}}}", scoped, tail);
        }
    }
    format!("${{{}}}", expr)
}
