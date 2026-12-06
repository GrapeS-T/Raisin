//! Deterministic `.manda` emitter. Output is plain GrapeLang source: no comptime, no special-casing,
//! so the standard compiler pipeline (checker + DCE) treats it like any hand-written module.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::Path;

use crate::analyze::{self, Info, SlotType};
use crate::direct;
use crate::kdl::{KdlNode, KdlValue};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Ui,
    Nodes,
}

impl Mode {
    pub fn parse(s: &str) -> Result<(Mode, bool), String> {
        match s {
            "ui" => Ok((Mode::Ui, false)),
            "direct" => Ok((Mode::Ui, true)),
            "nodes" => Ok((Mode::Nodes, false)),
            other => Err(format!(
                "unknown --mode '{}' (expected 'ui', 'direct', or 'nodes')",
                other
            )),
        }
    }
}

pub struct Spec<'a> {
    pub source_name: &'a str,
    pub source_text: &'a str,
    pub base_dir: Option<&'a Path>,
    pub module: &'a str,
    pub base_name: Option<&'a str>,
    pub package: &'a str,
    pub raisin_package: &'a str,
    pub mode: Mode,
    pub direct: bool,
}

pub struct Output {
    pub text: String,
    pub slots: usize,
    pub events: usize,
    pub nodes: usize,
}

fn fnv1a_update(mut h: u64, s: &str) -> u64 {
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn fnv1a_all(primary: &str, includes: &[(String, String)]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    h = fnv1a_update(h, primary);
    for (rel, content) in includes {
        h = fnv1a_update(h, "\0");
        h = fnv1a_update(h, rel);
        h = fnv1a_update(h, "\0");
        h = fnv1a_update(h, content);
    }
    h
}

pub fn is_ident(s: &str) -> bool {
    let mut ch = s.chars();
    matches!(ch.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && ch.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub fn is_package(s: &str) -> bool {
    !s.is_empty() && s.split('.').all(is_ident)
}

/// `cityKey` -> `CITY_KEY`, `open_locs` -> `OPEN_LOCS`, `a-b.c` -> `A_B_C`.
pub fn const_name(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_lower = false;
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() {
            if c.is_ascii_uppercase() && prev_lower {
                out.push('_');
            }
            out.push(c.to_ascii_uppercase());
            prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        } else {
            if !out.ends_with('_') {
                out.push('_');
            }
            prev_lower = false;
        }
    }
    out.trim_matches('_').to_string()
}

/// `cityKey` -> `CityKey`, `open_locs` -> `OpenLocs`, `pick-city` -> `PickCity`,
/// `__card_0__expanded` -> `Card0Expanded`.
pub fn pascal_ident(raw: &str) -> String {
    let mut out = String::new();
    let mut up = true;
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() {
            if up {
                out.push(c.to_ascii_uppercase());
                up = false;
            } else {
                out.push(c);
            }
        } else {
            up = true;
        }
    }
    if out.is_empty() {
        out.push_str("Item");
    }
    out
}

pub fn derive_base_name(module: &str, explicit: Option<&str>) -> String {
    if let Some(b) = explicit {
        if !b.is_empty() {
            return b.to_string();
        }
    }
    if module.len() > 3 && module.ends_with("Gen") {
        module[..module.len() - 3].to_string()
    } else {
        module.to_string()
    }
}

pub fn manda_str(s: &str) -> Result<String, String> {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '"' => o.push_str("\\\""),
            '\n' => o.push_str("\\n"),
            '\t' => o.push_str("\\t"),
            '\r' => o.push_str("\\r"),
            c if (c as u32) < 0x20 => {
                return Err(format!(
                    "string contains unsupported control character U+{:04X}: {:?}",
                    c as u32, s
                ));
            }
            c => o.push(c),
        }
    }
    o.push('"');
    Ok(o)
}

pub fn value_expr(v: &KdlValue) -> Result<String, String> {
    Ok(match v {
        KdlValue::Null => "RaisinValue.nullVal()".to_string(),
        KdlValue::Bool(b) => format!("RaisinValue.ofBool({})", b),
        KdlValue::Int(n) => {
            if *n >= i32::MIN as i64 && *n <= i32::MAX as i64 {
                if *n == i32::MIN as i64 {
                    "RaisinValue.ofInt((-2147483647 - 1))".to_string()
                } else {
                    format!("RaisinValue.ofInt({})", n)
                }
            } else if *n == i64::MIN {
                "RaisinValue.ofLong((-9223372036854775807 - 1))".to_string()
            } else {
                format!("RaisinValue.ofLong({})", n)
            }
        }
        KdlValue::Float(f) => {
            if !f.is_finite() {
                return Err(format!(
                    "non-finite KDL float ({}) cannot be emitted as a literal",
                    f
                ));
            }
            let mut s = format!("{}", f);
            if !s.contains('.') {
                s.push_str(".0");
            }
            format!("RaisinValue.ofDouble({})", s)
        }
        KdlValue::String(s) => format!("RaisinValue.ofString({})", manda_str(s)?),
    })
}

/// Pre-order flatten so helper ids are stable and children are always emitted after parents.
fn flatten<'a>(node: &'a KdlNode, out: &mut Vec<(&'a KdlNode, Vec<usize>)>) -> usize {
    let id = out.len();
    out.push((node, Vec::new()));
    let mut kids = Vec::with_capacity(node.children.len());
    for c in &node.children {
        kids.push(flatten(c, out));
    }
    out[id].1 = kids;
    id
}

pub fn generate(spec: &Spec, validate: bool) -> Result<Output, String> {
    if !is_ident(spec.module) {
        return Err(format!("invalid --module '{}': must be an identifier", spec.module));
    }
    if !is_package(spec.package) {
        return Err(format!("invalid --package '{}'", spec.package));
    }
    if !is_package(spec.raisin_package) {
        return Err(format!("invalid raisin package '{}'", spec.raisin_package));
    }
    let ui = spec.mode == Mode::Ui;
    let direct_mode = ui && spec.direct;
    let info: Info =
        analyze::analyze_with_dir(spec.source_text, spec.source_name, spec.base_dir, validate && ui)?;

    let base_name = derive_base_name(spec.module, spec.base_name);
    if ui && !is_ident(&base_name) {
        return Err(format!("invalid base name '{}': must be an identifier", base_name));
    }

    // Constants (ui mode only): sorted, collision-checked.
    let mut consts: Vec<(String, String, &'static str)> = Vec::new();
    let mut slot_methods: Vec<(String, String, String, SlotType)> = Vec::new(); // (CONST, slot, Pascal, ty)
    let mut event_methods: Vec<(String, String, String, bool)> = Vec::new(); // (CONST, event, Pascal, has_payload)

    if ui {
        let mut seen_consts: BTreeMap<String, String> = BTreeMap::new();
        let mut seen_slot_methods: BTreeMap<String, String> = BTreeMap::new();
        let slots: BTreeSet<String> = info.all_slots();
        for s in &slots {
            let cn = format!("SLOT_{}", const_name(s));
            if let Some(prev) = seen_consts.insert(cn.clone(), s.clone()) {
                return Err(format!(
                    "{}: slots '{}' and '{}' both map to constant {}; rename one",
                    spec.source_name, prev, s, cn
                ));
            }
            consts.push((cn.clone(), s.clone(), "slot"));

            let pm = pascal_ident(s);
            if let Some(prev) = seen_slot_methods.insert(pm.clone(), s.clone()) {
                return Err(format!(
                    "{}: slots '{}' and '{}' both map to State method suffix {}; rename one",
                    spec.source_name, prev, s, pm
                ));
            }
            let ty = info.slot_types.get(s).copied().unwrap_or(SlotType::String);
            slot_methods.push((cn, s.clone(), pm, ty));
        }

        let mut seen_ev_methods: BTreeMap<String, String> = BTreeMap::new();
        for (e, ev_info) in &info.events {
            let cn = format!("EV_{}", const_name(e));
            if let Some(prev) = seen_consts.insert(cn.clone(), e.clone()) {
                return Err(format!(
                    "{}: events '{}' and '{}' both map to constant {}; rename one",
                    spec.source_name, prev, e, cn
                ));
            }
            consts.push((cn.clone(), e.clone(), "event"));

            let pm = pascal_ident(e);
            if let Some(prev) = seen_ev_methods.insert(pm.clone(), e.clone()) {
                return Err(format!(
                    "{}: events '{}' and '{}' both map to Actions method on{}; rename one",
                    spec.source_name, prev, e, pm
                ));
            }
            event_methods.push((cn, e.clone(), pm, ev_info.has_payload));
        }
    }

    let has_state_cls = ui && !slot_methods.is_empty();
    let has_actions = ui && !event_methods.is_empty();

    // Direct lowering or KdlNode flattening
    let mut flat: Vec<(&KdlNode, Vec<usize>)> = Vec::new();
    let mut root_ids: Vec<usize> = Vec::new();
    let direct_out = if direct_mode {
        Some(direct::emit_direct(&info, spec.module)?)
    } else {
        let roots: Vec<&KdlNode> = if ui {
            info.root_nodes.iter().collect()
        } else {
            info.doc.nodes.iter().collect()
        };
        for r in &roots {
            root_ids.push(flatten(r, &mut flat));
        }
        None
    };

    // Compute exact minimal imports (strict GrapeLang unused-import hygiene!)
    let mut need_gravity = false;
    let mut need_runnable = has_state_cls;
    let mut need_array_list = !ui || slot_methods.iter().any(|(_, _, _, t)| *t == SlotType::List);
    let mut raisin_imports: BTreeSet<&'static str> = BTreeSet::new();

    if ui {
        if has_state_cls {
            raisin_imports.insert("RaisinStore");
            if slot_methods.iter().any(|(_, _, _, t)| *t == SlotType::Record) {
                raisin_imports.insert("RaisinValue.RaisinRecord");
            }
            if slot_methods.iter().any(|(_, _, _, t)| *t == SlotType::Value) {
                raisin_imports.insert("RaisinValue");
            }
        }
        if has_actions {
            raisin_imports.insert("RaisinCallbacks.RaisinEventListener");
            raisin_imports.insert("RaisinView");
            raisin_imports.insert("RaisinStore");
            raisin_imports.insert("RaisinValue");
        }
        if let Some(ref dout) = direct_out {
            raisin_imports.insert("RaisinCallbacks.RaisinTreeBuilder");
            raisin_imports.insert("RaisinNode");
            raisin_imports.insert("RaisinStore");
            if dout.needs.gravity {
                need_gravity = true;
            }
            if dout.needs.array_list {
                need_array_list = true;
            }
            if dout.needs.metrics {
                raisin_imports.insert("RaisinMetrics");
            }
            if dout.needs.style {
                raisin_imports.insert("RaisinStyle");
            }
            if dout.needs.action {
                raisin_imports.insert("RaisinNode.RaisinAction");
            }
            if dout.needs.value {
                raisin_imports.insert("RaisinValue");
            }
            if dout.needs.i18n {
                raisin_imports.insert("RaisinI18n");
            }
        } else {
            raisin_imports.insert("KdlNode");
            raisin_imports.insert("RaisinKdl.KdlCompiledDocument");
            raisin_imports.insert("RaisinValue");
        }
    } else {
        need_runnable = false;
        raisin_imports.insert("KdlNode");
        raisin_imports.insert("RaisinValue");
    }

    let hash = fnv1a_all(spec.source_text, &info.included_sources);
    let node_count = match &direct_out {
        Some(d) => d.node_count,
        None => flat.len(),
    };

    let mut o = String::with_capacity(4096 + node_count * 160);
    let _ = writeln!(
        o,
        "# @generated by raisin-gen {} from {} (fnv1a={:016x}). DO NOT EDIT.",
        VERSION, spec.source_name, hash
    );
    let _ = writeln!(o, "package {}", spec.package);
    o.push('\n');

    if need_gravity {
        o.push_str("import android.view.Gravity\n");
    }
    if need_runnable {
        o.push_str("import java.lang.Runnable\n");
    }
    if need_array_list {
        o.push_str("import java.util.ArrayList\n");
    }
    if !raisin_imports.is_empty() {
        let joined: Vec<&str> = raisin_imports.into_iter().collect();
        let _ = writeln!(
            o,
            "from {} import {}",
            spec.raisin_package,
            joined.join(", ")
        );
    }
    o.push('\n');

    // Emit typed <Base>Actions interface + dispatcher (native DEX interface, 0% Proxy)
    if has_actions {
        let actions_iface = format!("{}Actions", base_name);
        let disp_cls = format!("_{}ActionsDispatcher", base_name);
        let _ = writeln!(o, "interface {}:", actions_iface);
        for (_, _, pm, has_payload) in &event_methods {
            if *has_payload {
                let _ = writeln!(o, "    sync fn on{}(payload: String) -> void", pm);
            } else {
                let _ = writeln!(o, "    sync fn on{}() -> void", pm);
            }
        }
        o.push('\n');
        let _ = writeln!(o, "class {} implements RaisinEventListener:", disp_cls);
        let _ = writeln!(o, "    actions: {}", actions_iface);
        o.push('\n');
        let _ = writeln!(o, "    init(actions: {}):", actions_iface);
        o.push_str("        self.actions = actions\n\n");
        o.push_str("    @override\n");
        o.push_str("    sync fn onEvent(eventName: String, arg0: RaisinValue, arg1: RaisinValue) -> void:\n");
        o.push_str("        val _a1 = arg1\n");
        o.push_str("        guard self.actions != null and eventName != null else: return\n");
        let any_payload = event_methods.iter().any(|(_, _, _, p)| *p);
        if any_payload {
            o.push_str("        val payload = arg0 != null ? arg0.asText() : \"\"\n");
        } else {
            o.push_str("        val _a0 = arg0\n");
        }
        o.push_str("        when eventName:\n");
        for (cn, _, pm, has_payload) in &event_methods {
            if *has_payload {
                let _ = writeln!(o, "            {}.{} -> self.actions.on{}(payload)", spec.module, cn, pm);
            } else {
                let _ = writeln!(o, "            {}.{} -> self.actions.on{}()", spec.module, cn, pm);
            }
        }
        o.push_str("            else -> val _ = 0\n\n");
    }

    // Emit typed <Base>State class wrapping RaisinStore
    if has_state_cls {
        let state_cls = format!("{}State", base_name);
        let _ = writeln!(o, "class {}:", state_cls);
        o.push_str("    store: RaisinStore\n\n");
        o.push_str("    init(store: RaisinStore):\n");
        o.push_str("        self.store = store != null ? store : RaisinStore.create()\n\n");
        o.push_str("    sync fn getStore() -> RaisinStore = self.store\n\n");
        o.push_str("    sync fn beginBatch() -> void:\n");
        o.push_str("        self.store.beginBatch()\n\n");
        o.push_str("    sync fn endBatch() -> void:\n");
        o.push_str("        self.store.endBatch()\n\n");
        o.push_str("    sync fn flushNow() -> void:\n");
        o.push_str("        self.store.flushNow()\n\n");
        o.push_str("    sync fn batch(block: Runnable) -> void:\n");
        o.push_str("        guard block != null else: return\n");
        o.push_str("        self.store.beginBatch()\n");
        o.push_str("        defer self.store.endBatch()\n");
        o.push_str("        block.run()\n\n");
        o.push_str("    sync fn batchAndFlush(block: Runnable) -> void:\n");
        o.push_str("        self.batch(block)\n");
        o.push_str("        self.store.flushNow()\n");

        for (cn, _, pm, ty) in &slot_methods {
            o.push('\n');
            let key_ref = format!("{}.{}", spec.module, cn);
            match ty {
                SlotType::String => {
                    let _ = writeln!(o, "    sync fn get{}(fallback: String = \"\") -> String = self.store.getString({}, fallback)", pm, key_ref);
                    let _ = writeln!(o, "    sync fn set{}(v: String) -> bool = self.store.setString({}, v)", pm, key_ref);
                }
                SlotType::Bool => {
                    let _ = writeln!(o, "    sync fn get{}(fallback: bool = false) -> bool = self.store.getBool({}, fallback)", pm, key_ref);
                    let _ = writeln!(o, "    sync fn set{}(v: bool) -> bool = self.store.setBool({}, v)", pm, key_ref);
                }
                SlotType::Int => {
                    let _ = writeln!(o, "    sync fn get{}(fallback: i32 = 0) -> i32 = self.store.getInt({}, fallback)", pm, key_ref);
                    let _ = writeln!(o, "    sync fn set{}(v: i32) -> bool = self.store.setInt({}, v)", pm, key_ref);
                }
                SlotType::Float => {
                    let _ = writeln!(o, "    sync fn get{}(fallback: f32 = 0.0f) -> f32 = self.store.getFloat({}, fallback)", pm, key_ref);
                    let _ = writeln!(o, "    sync fn set{}(v: f32) -> bool = self.store.setFloat({}, v)", pm, key_ref);
                }
                SlotType::List => {
                    let _ = writeln!(o, "    sync fn get{}() -> ArrayList = self.store.get({}).asList()", pm, key_ref);
                    let _ = writeln!(o, "    sync fn set{}(v: ArrayList) -> bool = self.store.setList({}, v)", pm, key_ref);
                }
                SlotType::Record => {
                    let _ = writeln!(o, "    sync fn get{}() -> RaisinRecord = self.store.get({}).asRecord()", pm, key_ref);
                    let _ = writeln!(o, "    sync fn set{}(v: RaisinRecord) -> bool = self.store.setRecord({}, v)", pm, key_ref);
                }
                SlotType::Object => {
                    let _ = writeln!(o, "    sync fn get{}() -> Object = self.store.get({}).objVal", pm, key_ref);
                    let _ = writeln!(o, "    sync fn set{}(v: Object) -> bool = self.store.setObject({}, v)", pm, key_ref);
                }
                SlotType::Value => {
                    let _ = writeln!(o, "    sync fn get{}() -> RaisinValue = self.store.get({})", pm, key_ref);
                    let _ = writeln!(o, "    sync fn set{}(v: RaisinValue) -> bool = self.store.set({}, v)", pm, key_ref);
                }
            }
        }
        o.push('\n');
    }

    // Direct mode tree builder adapter class
    if direct_mode {
        let builder_cls = format!("_{}TreeBuilder", spec.module);
        let _ = writeln!(o, "class {} implements RaisinTreeBuilder:", builder_cls);
        o.push_str("    @override\n");
        o.push_str("    sync fn build(store: RaisinStore) -> RaisinNode:\n");
        let _ = writeln!(o, "        return {}.buildTree(store)", spec.module);
        o.push('\n');
    }

    // Main module object
    let _ = writeln!(o, "object {}:", spec.module);

    for (name, val, _) in &consts {
        let _ = writeln!(o, "    const {}: String = {}", name, manda_str(val)?);
    }
    if !consts.is_empty() {
        o.push('\n');
    }

    if has_state_cls {
        let state_cls = format!("{}State", base_name);
        let _ = writeln!(
            o,
            "    static sync fn state(store: RaisinStore) -> {} = {}(store)\n",
            state_cls, state_cls
        );
    }

    if has_actions {
        let actions_iface = format!("{}Actions", base_name);
        let disp_cls = format!("_{}ActionsDispatcher", base_name);
        let _ = writeln!(
            o,
            "    static sync fn bindActions(view: RaisinView, actions: {}) -> void:",
            actions_iface
        );
        o.push_str("        guard view != null and actions != null else: return\n");
        let _ = writeln!(o, "        bindActionsToStore(view.store, actions)\n");

        let _ = writeln!(
            o,
            "    static sync fn bindActionsToStore(store: RaisinStore, actions: {}) -> void:",
            actions_iface
        );
        o.push_str("        guard store != null and actions != null else: return\n");
        let _ = writeln!(o, "        store.onEvent({}(actions))\n", disp_cls);
    }

    if let Some(dout) = direct_out {
        o.push_str(&dout.methods_code);
    } else if ui {
        o.push_str("    volatile cached: KdlCompiledDocument = null\n\n");
        o.push_str("    static sync fn buildDocument() -> KdlCompiledDocument:\n");
        o.push_str("        val hit = cached\n        if hit != null:\n            return hit\n");
        o.push_str("        val doc = KdlCompiledDocument()\n");
        for (k, v) in &info.state_entries {
            let _ = writeln!(o, "        doc.stateOrder.add({})", manda_str(k)?);
            let _ = writeln!(o, "        doc.stateDefaults.put({}, {})", manda_str(k)?, value_expr(v)?);
        }
        for id in &root_ids {
            let _ = writeln!(o, "        doc.rootNodes.add(_n{}())", id);
        }
        o.push_str("        cached = doc\n        return doc\n");
    } else {
        o.push_str("    volatile cached: ArrayList = null\n\n");
        o.push_str("    static sync fn buildNodes() -> ArrayList:\n");
        o.push_str("        val hit = cached\n        if hit != null:\n            return hit\n");
        o.push_str("        val list = ArrayList()\n");
        for id in &root_ids {
            let _ = writeln!(o, "        list.add(_n{}())", id);
        }
        o.push_str("        cached = list\n        return list\n");
    }

    for (id, (node, kids)) in flat.iter().enumerate() {
        o.push('\n');
        let _ = writeln!(o, "    static sync fn _n{}() -> KdlNode:", id);
        let _ = writeln!(o, "        val n = KdlNode({}, \"\")", manda_str(&node.name)?);
        for a in &node.args {
            let _ = writeln!(o, "        n.addArg({})", value_expr(a)?);
        }
        for (k, v) in &node.props {
            let _ = writeln!(o, "        n.setProp({}, {})", manda_str(k)?, value_expr(v)?);
        }
        for k in kids {
            let _ = writeln!(o, "        n.addChild(_n{}())", k);
        }
        o.push_str("        return n\n");
    }

    Ok(Output {
        text: o,
        slots: slot_methods.len(),
        events: event_methods.len(),
        nodes: node_count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec<'a>(src: &'a str, mode: Mode, direct: bool) -> Spec<'a> {
        Spec {
            source_name: "t.kdl",
            source_text: src,
            base_dir: None,
            module: "TGen",
            base_name: None,
            package: "org.x.y",
            raisin_package: "org.grapesnt.raisin",
            mode,
            direct,
        }
    }

    #[test]
    fn const_names() {
        assert_eq!(const_name("cityKey"), "CITY_KEY");
        assert_eq!(const_name("open_locs"), "OPEN_LOCS");
        assert_eq!(const_name("a-b.c"), "A_B_C");
        assert_eq!(const_name("quickRow1"), "QUICK_ROW1");
        assert_eq!(pascal_ident("open_locs"), "OpenLocs");
        assert_eq!(pascal_ident("cityKey"), "CityKey");
        assert_eq!(derive_base_name("WeatherUiGen", None), "WeatherUi");
    }

    #[test]
    fn ui_output_is_deterministic_typed_and_sorted() {
        let src = "state { zeta 1\n alpha \"a\"\n flag #true }\nvstack { text \"${zeta}\" onTap=\"go\" payload=\"${alpha}\"\n button \"b\" onTap=\"back\"\n each \"items\" as=\"it\" { text \"${it.name}\" } }\n";
        let a = generate(&spec(src, Mode::Ui, false), true).unwrap();
        let b = generate(&spec(src, Mode::Ui, false), true).unwrap();
        assert_eq!(a.text, b.text);
        let al = a.text.find("SLOT_ALPHA").unwrap();
        let ze = a.text.find("SLOT_ZETA").unwrap();
        assert!(al < ze, "slots must be sorted");
        let ba = a.text.find("EV_BACK").unwrap();
        let go = a.text.find("EV_GO").unwrap();
        assert!(ba < go, "events must be sorted");
        assert!(a.text.contains("class TState:"));
        assert!(a.text.contains("sync fn setAlpha(v: String) -> bool"));
        assert!(a.text.contains("sync fn setZeta(v: i32) -> bool"));
        assert!(a.text.contains("sync fn setFlag(v: bool) -> bool"));
        assert!(a.text.contains("sync fn setItems(v: ArrayList) -> bool"));
        assert!(a.text.contains("sync fn batch(block: Runnable) -> void:"));
        assert!(a.text.contains("interface TActions:"));
        assert!(a.text.contains("sync fn onBack() -> void"));
        assert!(a.text.contains("sync fn onGo(payload: String) -> void"));
        assert!(a.text.contains("static sync fn bindActions(view: RaisinView, actions: TActions) -> void:"));
        assert!(a.text.contains("static sync fn buildDocument() -> KdlCompiledDocument:"));
        assert!(!a.text.contains("comptime"));
    }

    #[test]
    fn direct_lowering_omits_kdl_runtime_imports() {
        let src = "state { city \"Tokyo\"\n show #true }\nvstack spacing=8 padT=\"sb+12\" {\n if \"show\" {\n text \"Hi ${city}\" onTap=\"open_locs\"\n }\n}\n";
        let o = generate(&spec(src, Mode::Ui, true), true).unwrap();
        assert!(!o.text.contains("RaisinKdl"), "direct mode must not import RaisinKdl:\n{}", o.text);
        assert!(!o.text.contains("KdlNode"), "direct mode must not import KdlNode:\n{}", o.text);
        assert!(o.text.contains("static sync fn initStore(store: RaisinStore) -> void:"));
        assert!(o.text.contains("static sync fn buildTree(store: RaisinStore) -> RaisinNode:"));
        assert!(o.text.contains("static sync fn treeBuilder() -> RaisinTreeBuilder:"));
        assert!(o.text.contains("RaisinMetrics.statusBarDp()"));
    }

    #[test]
    fn nodes_mode_and_literals() {
        let src = "cfg \"a\\n\\\"q\\\"\" ratio=1.5 big=5000000000 neg=-3 flag=#true empty=#null tiny=0.0000001\n";
        let o = generate(&spec(src, Mode::Nodes, false), true).unwrap();
        assert!(o.text.contains("static sync fn buildNodes() -> ArrayList:"));
        assert!(o.text.contains("RaisinValue.ofString(\"a\\n\\\"q\\\"\")"));
        assert!(o.text.contains("RaisinValue.ofLong(5000000000)"));
        assert!(o.text.contains("RaisinValue.ofInt(-3)"));
        assert!(o.text.contains("RaisinValue.ofDouble(0.0000001)"));
        assert!(o.text.contains("RaisinValue.nullVal()"));
    }

    #[test]
    fn slot_collision_is_an_error() {
        let src = "state { cityKey 1\n city_key 2 }\nvstack { text \"x\" }\n";
        let e = generate(&spec(src, Mode::Ui, false), true).err().unwrap();
        assert!(e.contains("SLOT_CITY_KEY"), "{e}");
    }

    #[test]
    fn real_weather_files_if_present() {
        for (f, m) in [
            ("weather_main_ui.kdl", Mode::Ui),
            ("weather_locations_ui.kdl", Mode::Ui),
            ("weather_search_ui.kdl", Mode::Ui),
            ("weather_config.kdl", Mode::Nodes),
        ] {
            let p = std::path::Path::new("../../examples/extera_weather/manda_src").join(f);
            if let Ok(src) = std::fs::read_to_string(&p) {
                let mut sp = spec(&src, m, false);
                sp.base_dir = p.parent();
                let o = generate(&sp, true).unwrap_or_else(|e| panic!("{f}: {e}"));
                assert!(o.nodes > 3);
            }
        }
    }
}
