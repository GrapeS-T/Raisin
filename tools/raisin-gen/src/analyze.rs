//! Raisin KDL 2.0 UI analysis: component resolution & expansion, tag validation (+ typo hints),
//! `state {}` / `each` scoping, typed slot inference, and event payload extraction.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use crate::components::{self, ExpandCtx, PropType};
use crate::kdl::{KdlDocument, KdlNode, KdlValue};

/// Exhaustive set of known Raisin KDL 2.0 UI and control tags (lowercase).
pub const KNOWN_RAISIN_UI_TAGS: &[&str] = &[
    // Control & schema
    "state",
    "each",
    "for",
    "if",
    "when",
    "unless",
    // Containers & layout
    "vstack",
    "column",
    "hstack",
    "row",
    "zstack",
    "box",
    "scroll",
    "scrollview",
    "hscroll",
    "grid",
    "card",
    "glass-card",
    "glasscard",
    "glass-pill",
    "glasspill",
    "section",
    // Text & media
    "text",
    "animated-text",
    "animatedtext",
    "image",
    "icon",
    "rect",
    "circle",
    "header-fade",
    "headerfade",
    "header",
    "tg-header",
    "tgheader",
    "gray-section",
    "graysection",
    "tg-footer",
    "tgfooter",
    "footer",
    "tg-shadow",
    "tgshadow",
    "shadow",
    "slot",
    "custom-view",
    "native-view",
    "divider",
    "divider-cell",
    "dividercell",
    "spacer",
    "avatar",
    // Controls & Telegram cells
    "button",
    "tg-row",
    "tgrow",
    "tg-switch",
    "tg-switch-row",
    "tgswitchrow",
    "tg-setting",
    "tg-setting-row",
    "tgsettingrow",
    "setting-cell",
    "settingcell",
    "header-settings",
    "headersettings",
    "text-field",
    "textfield",
    "input",
    "slider",
    "progress",
    "wavy-seekbar",
    "player-seekbar",
    "wavyseekbar",
    "spinner",
    "tabs",
    "segments",
];

const EVENT_PROPS: &[&str] = &["onTap", "emit", "onChange", "onLongTap", "onLongPress", "onSlide", "onTab"];
const VALUE_EVENT_PROPS: &[&str] = &["onChange", "onSlide", "onTab"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SlotType {
    String,
    Bool,
    Int,
    Float,
    List,
    Record,
    Object,
    Value,
}

impl SlotType {
    pub fn from_prop_type(p: PropType) -> Self {
        match p {
            PropType::String => SlotType::String,
            PropType::Bool => SlotType::Bool,
            PropType::Int => SlotType::Int,
            PropType::Float => SlotType::Float,
            PropType::List => SlotType::List,
            PropType::Record => SlotType::Record,
            PropType::Object => SlotType::Object,
            PropType::Any => SlotType::Value,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct EventInfo {
    pub has_payload: bool,
}

#[derive(Clone, Debug)]
pub struct Info {
    pub doc: KdlDocument,
    /// `state {}` defaults in first-declaration order (order is semantic: `stateOrder`).
    pub state_entries: Vec<(String, KdlValue)>,
    pub state_slots: BTreeSet<String>,
    pub each_slots: BTreeSet<String>,
    /// Slots referenced via `@slot`, `${interp}`, `bind=`, `inc:`/`toggle:` and if/when/unless.
    pub ref_slots: BTreeSet<String>,
    /// Sorted slot types for typed `<Module>State` generation.
    pub slot_types: BTreeMap<String, SlotType>,
    /// Sorted unique events with payload metadata for `<Module>Actions` generation.
    pub events: BTreeMap<String, EventInfo>,
    pub root_nodes: Vec<KdlNode>,
    /// Deterministic list of `(rel_path, content)` for any `include`/`import`ed files.
    pub included_sources: Vec<(String, String)>,
}

impl Info {
    /// Every slot this document declares or reads (sorted, deduplicated).
    pub fn all_slots(&self) -> BTreeSet<String> {
        self.state_slots
            .iter()
            .chain(self.each_slots.iter())
            .chain(self.ref_slots.iter())
            .cloned()
            .collect()
    }
}

struct Ctx<'a> {
    label: &'a str,
    has_state_block: bool,
    state_slots: BTreeSet<String>,
    each_slots: BTreeSet<String>,
    ref_slots: BTreeSet<String>,
    slot_types: BTreeMap<String, SlotType>,
    explicit_slot_types: HashSet<String>,
    events: BTreeMap<String, EventInfo>,
    locals: Vec<String>,
}

impl<'a> Ctx<'a> {
    fn refine_slot_type(&mut self, slot: &str, ty: SlotType) {
        if self.explicit_slot_types.contains(slot) {
            return;
        }
        match self.slot_types.get(slot).copied() {
            None | Some(SlotType::Value) => {
                self.slot_types.insert(slot.to_string(), ty);
            }
            Some(existing) if existing == ty => {}
            Some(SlotType::Int) if ty == SlotType::Float => {
                self.slot_types.insert(slot.to_string(), SlotType::Float);
            }
            _ => {}
        }
    }
}

#[allow(dead_code)]
pub fn analyze(src: &str, label: &str, validate_ui: bool) -> Result<Info, String> {
    analyze_with_dir(src, label, None, validate_ui)
}

pub fn analyze_with_dir(
    src: &str,
    label: &str,
    base_dir: Option<&Path>,
    validate_ui: bool,
) -> Result<Info, String> {
    let doc = KdlDocument::parse(src).map_err(|e| format!("KDL parse error in '{}': {}", label, e))?;

    if !validate_ui {
        return Ok(Info {
            root_nodes: doc.nodes.clone(),
            doc,
            state_entries: Vec::new(),
            state_slots: BTreeSet::new(),
            each_slots: BTreeSet::new(),
            ref_slots: BTreeSet::new(),
            slot_types: BTreeMap::new(),
            events: BTreeMap::new(),
            included_sources: Vec::new(),
        });
    }

    let bundle = components::load_with_includes(&doc, base_dir, label)?;

    let mut has_state_block = false;
    let mut state_order: Vec<String> = Vec::new();
    let mut state_map: HashMap<String, KdlValue> = HashMap::new();
    let mut state_prop_types: HashMap<String, PropType> = HashMap::new();
    let mut explicit_slot_types: HashSet<String> = HashSet::new();
    let mut raw_root_nodes: Vec<KdlNode> = Vec::new();

    for node in &bundle.nodes {
        if node.name.eq_ignore_ascii_case("state") {
            has_state_block = true;
            let mut extracted = Vec::new();
            components::extract_state_node(node, &mut extracted, label)?;
            for (k, v, explicit_ty) in extracted {
                if !state_map.contains_key(&k) {
                    state_order.push(k.clone());
                }
                let ty = explicit_ty.unwrap_or_else(|| components::infer_literal_type(&v));
                if explicit_ty.is_some() {
                    explicit_slot_types.insert(k.clone());
                }
                state_prop_types.insert(k.clone(), ty);
                state_map.insert(k, v);
            }
        } else {
            raw_root_nodes.push(node.clone());
        }
    }

    let mut state_entries: Vec<(String, KdlValue)> = state_order
        .iter()
        .filter_map(|k| state_map.get(k).map(|v| (k.clone(), v.clone())))
        .collect();
    let mut state_order_seen: HashSet<String> = state_order.iter().cloned().collect();

    // Expand custom components at compile time (validating props, types, scoping local state)
    let root_nodes = if !bundle.components.is_empty() {
        let mut exp_ctx = ExpandCtx {
            label,
            components: &bundle.components,
            state_types: &mut state_prop_types,
            state_entries: &mut state_entries,
            state_order_seen: &mut state_order_seen,
            instance_counters: HashMap::new(),
            active_stack: Vec::new(),
        };
        components::expand_nodes(&raw_root_nodes, &mut exp_ctx)?
    } else {
        raw_root_nodes
    };

    let state_slots: BTreeSet<String> = state_entries.iter().map(|(k, _)| k.clone()).collect();
    let mut slot_types: BTreeMap<String, SlotType> = BTreeMap::new();
    for (k, v) in &state_entries {
        let ty = match state_prop_types.get(k).copied() {
            Some(PropType::Any) => match v {
                KdlValue::Null => SlotType::Value,
                _ => SlotType::from_prop_type(components::infer_literal_type(v)),
            },
            Some(pt) => SlotType::from_prop_type(pt),
            None => SlotType::from_prop_type(components::infer_literal_type(v)),
        };
        slot_types.insert(k.clone(), ty);
    }

    let mut cx = Ctx {
        label,
        has_state_block,
        state_slots,
        each_slots: BTreeSet::new(),
        ref_slots: BTreeSet::new(),
        slot_types,
        explicit_slot_types,
        events: BTreeMap::new(),
        locals: Vec::new(),
    };

    for node in &root_nodes {
        validate_node(node, &mut cx)?;
    }

    // Ensure every slot in all_slots has a concrete SlotType (defaulting unresolved Value -> String or Object)
    let all: BTreeSet<String> = cx
        .state_slots
        .iter()
        .chain(cx.each_slots.iter())
        .chain(cx.ref_slots.iter())
        .cloned()
        .collect();
    for s in all {
        cx.slot_types.entry(s).or_insert(SlotType::String);
    }

    Ok(Info {
        doc,
        state_entries,
        state_slots: cx.state_slots,
        each_slots: cx.each_slots,
        ref_slots: cx.ref_slots,
        slot_types: cx.slot_types,
        events: cx.events,
        root_nodes,
        included_sources: bundle.included_sources,
    })
}

fn tag_error(label: &str, msg: String) -> String {
    format!("KDL UI error in '{}': {}", label, msg)
}

fn validate_node(node: &KdlNode, cx: &mut Ctx) -> Result<(), String> {
    let tag = node.name.to_ascii_lowercase();
    if !KNOWN_RAISIN_UI_TAGS.contains(&tag.as_str()) {
        let hint = fuzzy(&tag, KNOWN_RAISIN_UI_TAGS);
        return Err(tag_error(cx.label, format!("unknown Raisin UI tag '{}'{}", node.name, hint)));
    }
    if tag == "state" {
        return Ok(());
    }

    if tag == "each" || tag == "for" {
        let list_key = node
            .args
            .first()
            .map(text)
            .or_else(|| node.prop_str("list").map(|s| s.to_string()))
            .unwrap_or_default();
        if list_key.is_empty() {
            return Err(tag_error(cx.label, format!("'{}' node requires a list slot name", node.name)));
        }
        let root = list_key.split('.').next().unwrap_or(&list_key);
        if !cx.locals.iter().any(|l| l == root) {
            cx.each_slots.insert(list_key.clone());
            if !list_key.contains('.') {
                cx.refine_slot_type(&list_key, SlotType::List);
            } else {
                cx.refine_slot_type(root, SlotType::Record);
            }
        }
        let alias = node.prop_str("as").unwrap_or("item").to_string();
        let saved = cx.locals.len();
        cx.locals.push(alias);
        cx.locals.push("index".to_string());
        for child in &node.children {
            validate_node(child, cx)?;
        }
        cx.locals.truncate(saved);
        return Ok(());
    }

    let is_cond = matches!(tag.as_str(), "if" | "when" | "unless");
    if is_cond {
        let slot = node
            .args
            .first()
            .map(text)
            .or_else(|| node.prop_str("slot").map(|s| s.to_string()))
            .unwrap_or_default();
        if slot.is_empty() {
            return Err(tag_error(cx.label, format!("'{}' node requires a condition slot name", node.name)));
        }
        slot_ref(&slot, cx, Some(SlotType::Bool))?;
    }

    for (idx, arg) in node.args.iter().enumerate() {
        if idx == 0 && is_cond {
            continue;
        }
        if let KdlValue::String(s) = arg {
            string_refs(s, cx, None)?;
        }
    }

    let node_has_payload = node.props.iter().any(|(k, _)| k == "payload");

    for (pk, pv) in &node.props {
        if pk == "bind" {
            if let KdlValue::String(b) = pv {
                if !b.is_empty() {
                    let hint_ty = match tag.as_str() {
                        "tg-switch" | "tg-switch-row" | "tgswitchrow" => Some(SlotType::Bool),
                        "slider" | "progress" | "wavy-seekbar" | "player-seekbar" | "wavyseekbar" => {
                            Some(SlotType::Float)
                        }
                        "tabs" | "segments" => Some(SlotType::Int),
                        "text-field" | "textfield" | "input" => Some(SlotType::String),
                        _ => None,
                    };
                    slot_ref(b, cx, hint_ty)?;
                }
            }
            continue;
        }
        if EVENT_PROPS.contains(&pk.as_str()) {
            if let KdlValue::String(ev) = pv {
                if let Some(t) = ev.strip_prefix("inc:") {
                    slot_ref(t, cx, Some(SlotType::Int))?;
                } else if let Some(t) = ev.strip_prefix("toggle:") {
                    slot_ref(t, cx, Some(SlotType::Bool))?;
                } else if !ev.is_empty() && !ev.starts_with('@') && !ev.contains("${") {
                    let has_payload = node_has_payload || VALUE_EVENT_PROPS.contains(&pk.as_str());
                    let entry = cx.events.entry(ev.clone()).or_default();
                    if has_payload {
                        entry.has_payload = true;
                    }
                } else {
                    string_refs(ev, cx, None)?;
                }
            }
            continue;
        }
        if let KdlValue::String(s) = pv {
            let hint = match pk.as_str() {
                "bitmap" => Some(SlotType::Object),
                "visible" | "hidden" | "bold" | "loading" | "checked" | "playing" | "clickable" => {
                    Some(SlotType::Bool)
                }
                "stagger" | "lines" | "badge" | "selected" | "columns" | "animDuration" => {
                    Some(SlotType::Int)
                }
                "grow" | "width" | "height" | "opacity" | "radius" | "spacing" | "size" => {
                    Some(SlotType::Float)
                }
                _ => None,
            };
            string_refs(s, cx, hint)?;
        }
    }

    for child in &node.children {
        validate_node(child, cx)?;
    }
    Ok(())
}

fn string_refs(s: &str, cx: &mut Ctx, direct_hint: Option<SlotType>) -> Result<(), String> {
    if let Some(rest) = s.strip_prefix('@') {
        if !rest.is_empty() {
            slot_ref(rest, cx, direct_hint)?;
        }
        return Ok(());
    }
    let b = s.as_bytes();
    let mut i = 0;
    while i + 1 < b.len() {
        if b[i] == b'$' && b[i + 1] == b'{' {
            if let Some(rel) = s[i + 2..].find('}') {
                let expr = s[i + 2..i + 2 + rel].trim().to_string();
                if !expr.is_empty() {
                    slot_ref(&expr, cx, Some(SlotType::String))?;
                }
                i += 2 + rel + 1;
                continue;
            }
        } else if b[i] == b'\\' && b[i + 1] == b'(' {
            if let Some(rel) = s[i + 2..].find(')') {
                let expr = s[i + 2..i + 2 + rel].trim().to_string();
                if !expr.is_empty() {
                    slot_ref(&expr, cx, Some(SlotType::String))?;
                }
                i += 2 + rel + 1;
                continue;
            }
        }
        i += 1;
    }
    Ok(())
}

fn is_slot_ident(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-')
}

fn slot_ref(expr: &str, cx: &mut Ctx, hint: Option<SlotType>) -> Result<(), String> {
    if expr.starts_with("t.") && expr.len() > 2 && !cx.locals.iter().any(|l| l == "t") {
        // Built-in RaisinI18n localization lookup (`${t.key}` / `@t.key`)
        return Ok(());
    }
    let root = expr.split('.').next().unwrap_or(expr);
    if cx.locals.iter().any(|l| l == root) {
        return Ok(());
    }
    let known_full = cx.state_slots.contains(expr) || cx.each_slots.contains(expr);
    let known_root = cx.state_slots.contains(root) || cx.each_slots.contains(root);
    if cx.has_state_block && !known_full && !known_root {
        let cands: Vec<&str> = cx
            .state_slots
            .iter()
            .chain(cx.each_slots.iter())
            .chain(cx.locals.iter())
            .map(|s| s.as_str())
            .collect();
        let hint_msg = fuzzy(expr, &cands);
        return Err(tag_error(cx.label, format!("unknown state slot '{}'{}", expr, hint_msg)));
    }
    let record = if known_full { expr } else { root };
    if is_slot_ident(record) || (known_full && record.split('.').all(is_slot_ident)) {
        cx.ref_slots.insert(record.to_string());
        if expr.contains('.') && !known_full {
            cx.refine_slot_type(root, SlotType::Record);
        } else if let Some(h) = hint {
            cx.refine_slot_type(record, h);
        }
    }
    Ok(())
}

pub fn text(v: &KdlValue) -> String {
    match v {
        KdlValue::String(s) => s.clone(),
        KdlValue::Int(n) => n.to_string(),
        KdlValue::Float(f) => f.to_string(),
        KdlValue::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        KdlValue::Null => String::new(),
    }
}

fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.is_empty() {
        return b.len();
    }
    if b.is_empty() {
        return a.len();
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut curr = vec![0usize; b.len() + 1];
    for (i, &ca) in a.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let cost = if ca == cb { 0 } else { 1 };
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b.len()]
}

/// ` (did you mean 'x'?)` for the closest candidate, or an empty string.
pub fn fuzzy(target: &str, candidates: &[&str]) -> String {
    let t = target.to_ascii_lowercase();
    let max_dist = (target.len() / 2).clamp(2, 4);
    let mut best: Option<(&str, usize)> = None;
    let mut sorted: Vec<&str> = candidates.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    for c in sorted {
        let d = levenshtein(&t, &c.to_ascii_lowercase());
        if d <= max_dist && best.is_none_or(|(_, bd)| d < bd) {
            best = Some((c, d));
        }
    }
    match best {
        Some((n, _)) => format!(" (did you mean '{}'?)", n),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UI: &str = r#"
state {
    city "Moscow"
    enabled #true
    count 5
}
vstack spacing=8 {
    text "Hello ${city}" onTap="open_locs"
    if "enabled" {
        each "items" as="it" {
            text "${it.label} #${index}" bold=@it.hot onTap="pick_item" payload="${index}"
        }
    }
    button "Plus" onTap="inc:count"
}
"#;

    #[test]
    fn collects_slots_types_and_events() {
        let i = analyze(UI, "t.kdl", true).unwrap();
        assert!(i.state_slots.contains("city"));
        assert!(i.each_slots.contains("items"));
        assert_eq!(i.slot_types.get("city"), Some(&SlotType::String));
        assert_eq!(i.slot_types.get("enabled"), Some(&SlotType::Bool));
        assert_eq!(i.slot_types.get("count"), Some(&SlotType::Int));
        assert_eq!(i.slot_types.get("items"), Some(&SlotType::List));
        assert_eq!(i.events.get("open_locs"), Some(&EventInfo { has_payload: false }));
        assert_eq!(i.events.get("pick_item"), Some(&EventInfo { has_payload: true }));
        let all = i.all_slots();
        assert!(all.contains("count") && all.contains("enabled") && !all.contains("it"));
    }

    #[test]
    fn component_expansion_props_slots_and_local_state() {
        let src = r#"
state {
    titleText "Weather"
    showExtra #true
}
component "InfoCard" props="heading:String, highlight:bool=false, onClick:String=\"\"" {
    state {
        expanded #false
    }
    glass-card onTap="@onClick" {
        text "${heading}" bold=@highlight onTap="toggle:expanded"
        if "expanded" {
            slot {
                text "Default fallback"
            }
        }
    }
}
vstack {
    info-card heading="@titleText" highlight=#true onClick="open_card" {
        text "Child content"
    }
    info-card heading="Second" scope="cardB"
}
"#;
        let info = analyze(src, "comp.kdl", true).unwrap();
        assert!(info.state_slots.contains("__info_card_0__expanded"));
        assert!(info.state_slots.contains("cardB__expanded"));
        assert_eq!(info.events.get("open_card"), Some(&EventInfo { has_payload: false }));
        // Ensure children slot got substituted
        assert_eq!(info.root_nodes.len(), 1);
        assert_eq!(info.root_nodes[0].children.len(), 2);
    }

    #[test]
    fn component_validates_missing_prop_and_type_mismatch() {
        let missing = r#"
component "Badge" props="label:String, count:i32" {
    text "${label}: ${count}"
}
vstack { badge label="Hi" }
"#;
        let e = analyze(missing, "m.kdl", true).unwrap_err();
        assert!(e.contains("missing required prop 'count'"), "{e}");

        let bad_ty = r#"
component "Badge" props="label:String, hot:bool=false" {
    text "${label}" bold=@hot
}
vstack { badge label="Hi" hot=42 }
"#;
        let e2 = analyze(bad_ty, "t.kdl", true).unwrap_err();
        assert!(e2.contains("expects bool, got i32"), "{e2}");
    }

    #[test]
    fn typo_in_tag_and_slot() {
        let e = analyze("state { x 1 }\nvstak { text \"hi\" }\n", "b.kdl", true).unwrap_err();
        assert!(e.contains("did you mean 'vstack'?"), "{e}");
        let e = analyze("state { city \"A\" }\nvstack { text \"${citi}\" }\n", "b.kdl", true).unwrap_err();
        assert!(e.contains("did you mean 'city'?"), "{e}");
    }

    #[test]
    fn nodes_mode_skips_ui_validation() {
        let i = analyze("anything-goes 1 foo=2 { bar }\n", "c.kdl", false).unwrap();
        assert_eq!(i.doc.nodes.len(), 1);
        assert!(i.ref_slots.is_empty());
    }
}
