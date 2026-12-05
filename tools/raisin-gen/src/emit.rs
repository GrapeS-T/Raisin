//! Deterministic `.manda` emitter. Output is plain GrapeLang source: no comptime, no special-casing,
//! so the standard compiler pipeline (checker + DCE) treats it like any hand-written module.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use crate::analyze::{self, Info};
use crate::kdl::{KdlNode, KdlValue};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Ui,
    Nodes,
}

impl Mode {
    pub fn parse(s: &str) -> Result<Mode, String> {
        match s {
            "ui" => Ok(Mode::Ui),
            "nodes" => Ok(Mode::Nodes),
            other => Err(format!("unknown --mode '{}' (expected 'ui' or 'nodes')", other)),
        }
    }
}

pub struct Spec<'a> {
    pub source_name: &'a str,
    pub source_text: &'a str,
    pub module: &'a str,
    pub package: &'a str,
    pub raisin_package: &'a str,
    pub mode: Mode,
}

pub struct Output {
    pub text: String,
    pub slots: usize,
    pub events: usize,
    pub nodes: usize,
}

fn fnv1a(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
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
    out.trim_end_matches('_').to_string()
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

fn value_expr(v: &KdlValue) -> Result<String, String> {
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
                return Err(format!("non-finite KDL float ({}) cannot be emitted as a literal", f));
            }
            // Display never uses exponent notation (manda lexer has none) and round-trips exactly.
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
    let info: Info = analyze::analyze(spec.source_text, spec.source_name, validate && ui)?;

    // Constants (ui mode only): sorted, collision-checked.
    let mut consts: Vec<(String, String, String)> = Vec::new(); // (CONST, value, kind)
    if ui {
        let mut seen: BTreeMap<String, String> = BTreeMap::new();
        let slots: BTreeSet<String> = info.all_slots();
        for s in &slots {
            let n = format!("SLOT_{}", const_name(s));
            if let Some(prev) = seen.insert(n.clone(), s.clone()) {
                return Err(format!(
                    "{}: slots '{}' and '{}' both map to constant {}; rename one",
                    spec.source_name, prev, s, n
                ));
            }
            consts.push((n, s.clone(), "slot".into()));
        }
        for e in &info.events {
            let n = format!("EV_{}", const_name(e));
            if let Some(prev) = seen.insert(n.clone(), e.clone()) {
                return Err(format!(
                    "{}: events '{}' and '{}' both map to constant {}; rename one",
                    spec.source_name, prev, e, n
                ));
            }
            consts.push((n, e.clone(), "event".into()));
        }
    }

    let roots: Vec<&KdlNode> = if ui {
        info.root_nodes.iter().collect()
    } else {
        info.doc.nodes.iter().collect()
    };
    let mut flat: Vec<(&KdlNode, Vec<usize>)> = Vec::new();
    let mut root_ids = Vec::with_capacity(roots.len());
    for r in &roots {
        root_ids.push(flatten(r, &mut flat));
    }

    let mut o = String::with_capacity(4096 + flat.len() * 160);
    let _ = writeln!(
        o,
        "# @generated by raisin-gen {} from {} (fnv1a={:016x}). DO NOT EDIT.",
        VERSION,
        spec.source_name,
        fnv1a(spec.source_text)
    );
    let _ = writeln!(o, "module {} alias {}", spec.module, spec.package);
    o.push('\n');
    if ui {
        let _ = writeln!(
            o,
            "from {} import KdlNode, RaisinKdl.KdlCompiledDocument, RaisinValue",
            spec.raisin_package
        );
    } else {
        o.push_str("import java.util.ArrayList\n");
        let _ = writeln!(o, "from {} import KdlNode, RaisinValue", spec.raisin_package);
    }
    o.push('\n');
    let _ = writeln!(o, "object {}:", spec.module);

    for (name, val, _) in &consts {
        let _ = writeln!(o, "    const {}: String = {}", name, manda_str(val)?);
    }
    if !consts.is_empty() {
        o.push('\n');
    }

    if ui {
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
        slots: consts.iter().filter(|c| c.2 == "slot").count(),
        events: consts.iter().filter(|c| c.2 == "event").count(),
        nodes: flat.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec<'a>(src: &'a str, mode: Mode) -> Spec<'a> {
        Spec {
            source_name: "t.kdl",
            source_text: src,
            module: "TGen",
            package: "org.x.y",
            raisin_package: "org.grapesnt.raisin",
            mode,
        }
    }

    #[test]
    fn const_names() {
        assert_eq!(const_name("cityKey"), "CITY_KEY");
        assert_eq!(const_name("open_locs"), "OPEN_LOCS");
        assert_eq!(const_name("a-b.c"), "A_B_C");
        assert_eq!(const_name("quickRow1"), "QUICK_ROW1");
    }

    #[test]
    fn ui_output_is_deterministic_and_sorted() {
        let src = "state { zeta 1\n alpha \"a\" }\nvstack { text \"${zeta}\" onTap=\"go\"\n button \"b\" onTap=\"back\" }\n";
        let a = generate(&spec(src, Mode::Ui), true).unwrap();
        let b = generate(&spec(src, Mode::Ui), true).unwrap();
        assert_eq!(a.text, b.text);
        let al = a.text.find("SLOT_ALPHA").unwrap();
        let ze = a.text.find("SLOT_ZETA").unwrap();
        assert!(al < ze, "slots must be sorted");
        let ba = a.text.find("EV_BACK").unwrap();
        let go = a.text.find("EV_GO").unwrap();
        assert!(ba < go, "events must be sorted");
        assert!(a.text.contains("static sync fn buildDocument() -> KdlCompiledDocument:"));
        assert!(!a.text.contains("comptime"));
    }

    #[test]
    fn nodes_mode_and_literals() {
        let src = "cfg \"a\\n\\\"q\\\"\" ratio=1.5 big=5000000000 neg=-3 flag=#true empty=#null tiny=0.0000001\n";
        let o = generate(&spec(src, Mode::Nodes), true).unwrap();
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
        let e = generate(&spec(src, Mode::Ui), true).err().unwrap();
        assert!(e.contains("SLOT_CITY_KEY"), "{e}");
    }

    #[test]
    fn real_weather_files_if_present() {
        for (f, m) in [("weather_ui.kdl", Mode::Ui), ("weather_config.kdl", Mode::Nodes)] {
            let p = std::path::Path::new("../../examples/extera_weather/manda_src").join(f);
            if let Ok(src) = std::fs::read_to_string(&p) {
                let o = generate(&spec(&src, m), true).unwrap_or_else(|e| panic!("{f}: {e}"));
                assert!(o.nodes > 3);
            }
        }
    }
}
