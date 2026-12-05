//! Raisin KDL 2.0 UI analysis: tag validation (+ typo hints), `state {}` / `each` scoping,
//! slot + event extraction. Moved out of the GrapeLang compiler (formerly `kdl_comptime.rs`).

use std::collections::{BTreeSet, HashMap};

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

const EVENT_PROPS: &[&str] = &["onTap", "emit", "onChange", "onLongTap", "onSlide", "onTab"];

#[derive(Clone, Debug)]
pub struct Info {
    pub doc: KdlDocument,
    /// `state {}` defaults in first-declaration order (order is semantic: `stateOrder`).
    pub state_entries: Vec<(String, KdlValue)>,
    pub state_slots: BTreeSet<String>,
    pub each_slots: BTreeSet<String>,
    /// Slots referenced via `@slot`, `${interp}`, `bind=`, `inc:`/`toggle:` and if/when/unless.
    pub ref_slots: BTreeSet<String>,
    pub events: BTreeSet<String>,
    pub root_nodes: Vec<KdlNode>,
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
    events: BTreeSet<String>,
    locals: Vec<String>,
}

pub fn analyze(src: &str, label: &str, validate_ui: bool) -> Result<Info, String> {
    let doc = KdlDocument::parse(src).map_err(|e| format!("KDL parse error in '{}': {}", label, e))?;

    let mut has_state_block = false;
    let mut state_order: Vec<String> = Vec::new();
    let mut state_map: HashMap<String, KdlValue> = HashMap::new();
    let mut root_nodes: Vec<KdlNode> = Vec::new();

    let put = |k: String, v: KdlValue, order: &mut Vec<String>, map: &mut HashMap<String, KdlValue>| {
        if !map.contains_key(&k) {
            order.push(k.clone());
        }
        map.insert(k, v);
    };

    for node in &doc.nodes {
        if node.name.eq_ignore_ascii_case("state") {
            has_state_block = true;
            if node.args.len() >= 2 {
                put(text(&node.args[0]), node.args[1].clone(), &mut state_order, &mut state_map);
            }
            for (pk, pv) in &node.props {
                put(pk.clone(), pv.clone(), &mut state_order, &mut state_map);
            }
            for child in &node.children {
                if let Some(v) = child.args.first() {
                    put(child.name.clone(), v.clone(), &mut state_order, &mut state_map);
                }
            }
        } else {
            root_nodes.push(node.clone());
        }
    }

    let state_entries: Vec<(String, KdlValue)> = state_order
        .iter()
        .filter_map(|k| state_map.get(k).map(|v| (k.clone(), v.clone())))
        .collect();

    let mut cx = Ctx {
        label,
        has_state_block,
        state_slots: state_order.into_iter().collect(),
        each_slots: BTreeSet::new(),
        ref_slots: BTreeSet::new(),
        events: BTreeSet::new(),
        locals: Vec::new(),
    };

    if validate_ui {
        for node in &root_nodes {
            validate_node(node, &mut cx)?;
        }
    }

    Ok(Info {
        doc,
        state_entries,
        state_slots: cx.state_slots,
        each_slots: cx.each_slots,
        ref_slots: cx.ref_slots,
        events: cx.events,
        root_nodes,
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
        slot_ref(&slot, cx)?;
    }

    for (idx, arg) in node.args.iter().enumerate() {
        if idx == 0 && is_cond {
            continue;
        }
        if let KdlValue::String(s) = arg {
            string_refs(s, cx)?;
        }
    }

    for (pk, pv) in &node.props {
        if pk == "bind" {
            if let KdlValue::String(b) = pv {
                if !b.is_empty() {
                    slot_ref(b, cx)?;
                }
            }
            continue;
        }
        if EVENT_PROPS.contains(&pk.as_str()) {
            if let KdlValue::String(ev) = pv {
                if let Some(t) = ev.strip_prefix("inc:") {
                    slot_ref(t, cx)?;
                } else if let Some(t) = ev.strip_prefix("toggle:") {
                    slot_ref(t, cx)?;
                } else if !ev.is_empty() && !ev.starts_with('@') && !ev.contains("${") {
                    cx.events.insert(ev.clone());
                } else {
                    string_refs(ev, cx)?;
                }
            }
            continue;
        }
        if let KdlValue::String(s) = pv {
            string_refs(s, cx)?;
        }
    }

    for child in &node.children {
        validate_node(child, cx)?;
    }
    Ok(())
}

fn string_refs(s: &str, cx: &mut Ctx) -> Result<(), String> {
    if let Some(rest) = s.strip_prefix('@') {
        if !rest.is_empty() {
            slot_ref(rest, cx)?;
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
                    slot_ref(&expr, cx)?;
                }
                i += 2 + rel + 1;
                continue;
            }
        } else if b[i] == b'\\' && b[i + 1] == b'(' {
            if let Some(rel) = s[i + 2..].find(')') {
                let expr = s[i + 2..i + 2 + rel].trim().to_string();
                if !expr.is_empty() {
                    slot_ref(&expr, cx)?;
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

fn slot_ref(expr: &str, cx: &mut Ctx) -> Result<(), String> {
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
        let hint = fuzzy(expr, &cands);
        return Err(tag_error(cx.label, format!("unknown state slot '{}'{}", expr, hint)));
    }
    let record = if known_full { expr } else { root };
    if is_slot_ident(record) || (known_full && record.split('.').all(is_slot_ident)) {
        cx.ref_slots.insert(record.to_string());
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
            text "${it.label} #${index}" bold=@it.hot
        }
    }
    button "Plus" onTap="inc:count"
}
"#;

    #[test]
    fn collects_slots_and_events() {
        let i = analyze(UI, "t.kdl", true).unwrap();
        assert!(i.state_slots.contains("city"));
        assert!(i.each_slots.contains("items"));
        assert!(i.events.contains("open_locs"));
        let all = i.all_slots();
        assert!(all.contains("count") && all.contains("enabled") && !all.contains("it"));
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
