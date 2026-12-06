//! Opt-in direct `RaisinNode` tree builder lowering (`--direct` / `direct=#true`).
//!
//! Bypasses runtime `KdlNode` interpretation and `RaisinKdl` completely so standard `manda` DCE
//! strips `raisin_kdl.manda` and `raisin_kdl_node.manda` when unused.
//! Each UI node is emitted as a small `static sync fn _dn<id>(...) -> RaisinNode` helper so
//! even large screens stay well within Dalvik's fast low-register window.

use std::fmt::Write;

use crate::analyze::{text, Info};
use crate::emit::{manda_str, value_expr};
use crate::kdl::{KdlNode, KdlValue};

#[derive(Default)]
pub struct DirectNeeds {
    pub gravity: bool,
    pub array_list: bool,
    pub metrics: bool,
    pub style: bool,
    pub action: bool,
    pub value: bool,
    pub i18n: bool,
}

pub struct DirectOutput {
    pub needs: DirectNeeds,
    pub methods_code: String,
    pub node_count: usize,
}

struct Emitter {
    needs: DirectNeeds,
    helpers: Vec<String>,
    node_count: usize,
    tmp_id: usize,
}

impl Emitter {
    fn new() -> Self {
        Self {
            needs: DirectNeeds::default(),
            helpers: Vec::new(),
            node_count: 0,
            tmp_id: 0,
        }
    }

    fn fresh(&mut self, prefix: &str) -> String {
        let id = self.tmp_id;
        self.tmp_id += 1;
        format!("_{}_{}", prefix, id)
    }

    fn lookup_val_expr(&mut self, expr: &str, locals: &[(String, String)]) -> Result<String, String> {
        let trimmed = expr.trim();
        if let Some((_, var)) = locals.iter().rev().find(|(k, _)| k == trimmed) {
            return Ok(var.clone());
        }
        if let Some(dot) = trimmed.find('.') {
            let root = &trimmed[..dot];
            if let Some((_, var)) = locals.iter().rev().find(|(k, _)| k == root) {
                let mut cur = var.clone();
                for seg in trimmed[dot + 1..].split('.') {
                    cur = format!("{}.getField({})", cur, manda_str(seg)?);
                }
                return Ok(cur);
            }
        }
        if let Some(i18n_key) = trimmed.strip_prefix("t.") {
            if !i18n_key.is_empty() && !locals.iter().any(|(k, _)| k == "t") {
                self.needs.i18n = true;
                self.needs.value = true;
                return Ok(format!("RaisinValue.ofString(RaisinI18n.t({}))", manda_str(i18n_key)?));
            }
        }
        Ok(format!("store.get({})", manda_str(trimmed)?))
    }

    fn string_expr(&mut self, raw: &str, locals: &[(String, String)]) -> Result<String, String> {
        if let Some(rest) = raw.strip_prefix('@') {
            let lv = self.lookup_val_expr(rest, locals)?;
            return Ok(format!("{}.asText()", lv));
        }
        if !raw.contains("${") && !raw.contains("\\(") {
            return manda_str(raw);
        }
        let mut parts: Vec<String> = Vec::new();
        let bytes = raw.as_bytes();
        let mut i = 0;
        let mut lit = String::new();
        while i < bytes.len() {
            if i + 1 < bytes.len() && bytes[i] == b'$' && bytes[i + 1] == b'{' {
                if let Some(rel) = raw[i + 2..].find('}') {
                    if !lit.is_empty() {
                        parts.push(manda_str(&lit)?);
                        lit.clear();
                    }
                    let expr = raw[i + 2..i + 2 + rel].trim();
                    let lv = self.lookup_val_expr(expr, locals)?;
                    parts.push(format!("{}.asText()", lv));
                    i += 2 + rel + 1;
                    continue;
                }
            } else if i + 1 < bytes.len() && bytes[i] == b'\\' && bytes[i + 1] == b'(' {
                if let Some(rel) = raw[i + 2..].find(')') {
                    if !lit.is_empty() {
                        parts.push(manda_str(&lit)?);
                        lit.clear();
                    }
                    let expr = raw[i + 2..i + 2 + rel].trim();
                    let lv = self.lookup_val_expr(expr, locals)?;
                    parts.push(format!("{}.asText()", lv));
                    i += 2 + rel + 1;
                    continue;
                }
            }
            let ch = raw[i..].chars().next().unwrap();
            lit.push(ch);
            i += ch.len_utf8();
        }
        if !lit.is_empty() {
            parts.push(manda_str(&lit)?);
        }
        if parts.is_empty() {
            return Ok("\"\"".to_string());
        }
        Ok(parts.join(" + "))
    }

    fn val_as_string(&mut self, v: &KdlValue, locals: &[(String, String)]) -> Result<String, String> {
        match v {
            KdlValue::String(s) => self.string_expr(s, locals),
            other => manda_str(&text(other)),
        }
    }

    fn val_as_float(&mut self, v: &KdlValue, fallback: f32, locals: &[(String, String)]) -> Result<String, String> {
        match v {
            KdlValue::Int(n) => Ok(format!("{}.0f", n)),
            KdlValue::Float(f) => Ok(float_lit(*f as f32)),
            KdlValue::Bool(b) => Ok(if *b { "1.0f" } else { "0.0f" }.to_string()),
            KdlValue::Null => Ok(float_lit(fallback)),
            KdlValue::String(s) => {
                if let Some(rest) = s.strip_prefix('@') {
                    let lv = self.lookup_val_expr(rest, locals)?;
                    return Ok(format!("{}.asFloat({})", lv, float_lit(fallback)));
                }
                let t = s.trim();
                if let Some(after) = t.strip_prefix("sb") {
                    self.needs.metrics = true;
                    let a = after.trim();
                    if a.is_empty() {
                        return Ok("RaisinMetrics.statusBarDp()".to_string());
                    }
                    if let Ok(d) = a.parse::<f32>() {
                        return Ok(format!("(RaisinMetrics.statusBarDp() + ({}))", float_lit(d)));
                    }
                }
                if let Some(after) = t.strip_prefix("nav") {
                    self.needs.metrics = true;
                    let a = after.trim();
                    if a.is_empty() {
                        return Ok("RaisinMetrics.navBarDp()".to_string());
                    }
                    if let Ok(d) = a.parse::<f32>() {
                        return Ok(format!("(RaisinMetrics.navBarDp() + ({}))", float_lit(d)));
                    }
                }
                if let Ok(d) = t.parse::<f32>() {
                    return Ok(float_lit(d));
                }
                Ok(float_lit(fallback))
            }
        }
    }

    fn val_as_int(&mut self, v: &KdlValue, fallback: i32, locals: &[(String, String)]) -> Result<String, String> {
        match v {
            KdlValue::Int(n) => Ok(format!("{}", *n as i32)),
            KdlValue::Float(f) => Ok(format!("{}", *f as i32)),
            KdlValue::Bool(b) => Ok(if *b { "1" } else { "0" }.to_string()),
            KdlValue::Null => Ok(format!("{}", fallback)),
            KdlValue::String(s) => {
                if let Some(rest) = s.strip_prefix('@') {
                    let lv = self.lookup_val_expr(rest, locals)?;
                    return Ok(format!("{}.asInt({})", lv, fallback));
                }
                if let Ok(n) = s.trim().parse::<i32>() {
                    return Ok(format!("{}", n));
                }
                Ok(format!("{}", fallback))
            }
        }
    }

    fn val_as_bool(&mut self, v: &KdlValue, fallback: bool, locals: &[(String, String)]) -> Result<String, String> {
        match v {
            KdlValue::Bool(b) => Ok(b.to_string()),
            KdlValue::Int(n) => Ok((*n != 0).to_string()),
            KdlValue::Float(f) => Ok((*f != 0.0).to_string()),
            KdlValue::Null => Ok(fallback.to_string()),
            KdlValue::String(s) => {
                if let Some(rest) = s.strip_prefix('@') {
                    let lv = self.lookup_val_expr(rest, locals)?;
                    return Ok(format!("{}.asBool({})", lv, fallback));
                }
                Ok(match s.as_str() {
                    "true" | "1" => "true".to_string(),
                    "false" | "0" | "" => "false".to_string(),
                    _ => fallback.to_string(),
                })
            }
        }
    }

    fn prop<'a>(kn: &'a KdlNode, key: &str) -> Option<&'a KdlValue> {
        kn.props.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    fn prop_str_expr(&mut self, kn: &KdlNode, key: &str, fallback: &str, locals: &[(String, String)]) -> Result<String, String> {
        match Self::prop(kn, key) {
            Some(v) => self.val_as_string(v, locals),
            None => manda_str(fallback),
        }
    }

    fn prop_float_expr(&mut self, kn: &KdlNode, key: &str, fallback: f32, locals: &[(String, String)]) -> Result<String, String> {
        match Self::prop(kn, key) {
            Some(v) => self.val_as_float(v, fallback, locals),
            None => Ok(float_lit(fallback)),
        }
    }

    fn prop_int_expr(&mut self, kn: &KdlNode, key: &str, fallback: i32, locals: &[(String, String)]) -> Result<String, String> {
        match Self::prop(kn, key) {
            Some(v) => self.val_as_int(v, fallback, locals),
            None => Ok(format!("{}", fallback)),
        }
    }

    fn prop_bool_expr(&mut self, kn: &KdlNode, key: &str, fallback: bool, locals: &[(String, String)]) -> Result<String, String> {
        match Self::prop(kn, key) {
            Some(v) => self.val_as_bool(v, fallback, locals),
            None => Ok(fallback.to_string()),
        }
    }

    fn gravity_expr(&mut self, spec: &str) -> String {
        let mut parts: Vec<&'static str> = Vec::new();
        for tok in spec.split('|') {
            match tok.trim().to_ascii_lowercase().as_str() {
                "center" => parts.push("Gravity.CENTER"),
                "center_vertical" | "centervertical" | "cv" => parts.push("Gravity.CENTER_VERTICAL"),
                "center_horizontal" | "centerhorizontal" | "ch" => parts.push("Gravity.CENTER_HORIZONTAL"),
                "left" | "start" => parts.push("Gravity.LEFT"),
                "right" | "end" => parts.push("Gravity.RIGHT"),
                "top" => parts.push("Gravity.TOP"),
                "bottom" => parts.push("Gravity.BOTTOM"),
                _ => {}
            }
        }
        if parts.is_empty() {
            "0".to_string()
        } else {
            self.needs.gravity = true;
            if parts.len() == 1 {
                parts[0].to_string()
            } else {
                format!("({})", parts.join(" | "))
            }
        }
    }

    fn emit_child_stmt(
        &mut self,
        buf: &mut String,
        kn: &KdlNode,
        parent_var: &str,
        add_method: &str,
        indent: &str,
        locals: &[(String, String)],
    ) -> Result<(), String> {
        let tag = kn.name.to_ascii_lowercase();
        if tag == "state" {
            return Ok(());
        }

        if tag == "each" || tag == "for" {
            self.needs.array_list = true;
            self.needs.value = true;
            let list_key = kn
                .args
                .first()
                .map(text)
                .or_else(|| kn.prop_str("list").map(str::to_string))
                .unwrap_or_default();
            let alias = kn.prop_str("as").unwrap_or("item").to_string();
            let list_val_expr = self.lookup_val_expr(&list_key, locals)?;
            let list_var = self.fresh("lst");
            let idx_var = self.fresh("i");
            let item_var = self.fresh("it");
            let idx_val_var = self.fresh("iv");
            let _ = writeln!(buf, "{}val {} = {}.asList()", indent, list_var, list_val_expr);
            let _ = writeln!(buf, "{}for {} in 0..{}.size():", indent, idx_var, list_var);
            let inner_indent = format!("{}    ", indent);
            let _ = writeln!(
                buf,
                "{}val _raw_{} = {}.get({}) as? RaisinValue",
                inner_indent, item_var, list_var, idx_var
            );
            let _ = writeln!(
                buf,
                "{}val {} = _raw_{} != null ? _raw_{} : RaisinValue.nullVal()",
                inner_indent, item_var, item_var, item_var
            );
            let _ = writeln!(
                buf,
                "{}val {} = RaisinValue.ofInt({})",
                inner_indent, idx_val_var, idx_var
            );
            let mut sub_locals = locals.to_vec();
            sub_locals.push((alias, item_var));
            sub_locals.push(("index".to_string(), idx_val_var));
            for c in &kn.children {
                self.emit_child_stmt(buf, c, parent_var, add_method, &inner_indent, &sub_locals)?;
            }
            return Ok(());
        }

        if matches!(tag.as_str(), "if" | "when" | "unless") {
            let slot_name = kn
                .args
                .first()
                .map(text)
                .or_else(|| kn.prop_str("slot").map(str::to_string))
                .unwrap_or_default();
            let cur_expr = self.lookup_val_expr(&slot_name, locals)?;
            let v_var = self.fresh("cv");
            let _ = writeln!(buf, "{}val {} = {}", indent, v_var, cur_expr);
            let cond_expr = if let Some(eq_v) = Self::prop(kn, "eq") {
                self.needs.value = true;
                format!("{}.deepEquals({})", v_var, value_expr(eq_v)?)
            } else if let Some(neq_v) = Self::prop(kn, "neq") {
                self.needs.value = true;
                format!("not {}.deepEquals({})", v_var, value_expr(neq_v)?)
            } else if let Some(gt_v) = Self::prop(kn, "gt") {
                format!("{}.asDouble(0.0) > {}", v_var, double_lit(gt_v))
            } else if let Some(lt_v) = Self::prop(kn, "lt") {
                format!("{}.asDouble(0.0) < {}", v_var, double_lit(lt_v))
            } else if let Some(gte_v) = Self::prop(kn, "gte") {
                format!("{}.asDouble(0.0) >= {}", v_var, double_lit(gte_v))
            } else if let Some(lte_v) = Self::prop(kn, "lte") {
                format!("{}.asDouble(0.0) <= {}", v_var, double_lit(lte_v))
            } else {
                format!("{}.isTruthy()", v_var)
            };
            let negate = tag == "unless" || kn.prop_bool("not").unwrap_or(false);
            let final_cond = if negate {
                format!("not ({})", cond_expr)
            } else {
                cond_expr
            };
            let _ = writeln!(buf, "{}if {}:", indent, final_cond);
            let inner_indent = format!("{}    ", indent);
            if kn.children.is_empty() {
                let _ = writeln!(buf, "{}val _ = 0", inner_indent);
            } else {
                for c in &kn.children {
                    self.emit_child_stmt(buf, c, parent_var, add_method, &inner_indent, locals)?;
                }
            }
            return Ok(());
        }

        // Emit a dedicated helper function `_dn<id>(store, ...locals...) -> RaisinNode`
        let fn_id = self.emit_node_helper(kn, locals)?;
        let mut call_args = vec!["store".to_string()];
        for (_, var) in locals {
            call_args.push(var.clone());
        }
        let _ = writeln!(
            buf,
            "{}{}.{}(_dn{}({}))",
            indent,
            parent_var,
            add_method,
            fn_id,
            call_args.join(", ")
        );
        Ok(())
    }

    fn emit_node_helper(&mut self, kn: &KdlNode, locals: &[(String, String)]) -> Result<usize, String> {
        let fn_id = self.helpers.len();
        self.helpers.push(String::new());
        self.node_count += 1;

        let mut params = vec!["store: RaisinStore".to_string()];
        let mut inner_locals: Vec<(String, String)> = Vec::with_capacity(locals.len());
        if !locals.is_empty() {
            self.needs.value = true;
        }
        for (idx, (k, _)) in locals.iter().enumerate() {
            let pvar = format!("_l{}", idx);
            params.push(format!("{}: RaisinValue", pvar));
            inner_locals.push((k.clone(), pvar));
        }

        let mut buf = String::new();
        let _ = writeln!(
            buf,
            "    static sync fn _dn{}({}) -> RaisinNode:",
            fn_id,
            params.join(", ")
        );
        let indent = "        ";
        let tag = kn.name.to_ascii_lowercase();
        let nv = "n";
        let a0_str = match kn.args.first() {
            Some(v) => Some(self.val_as_string(v, &inner_locals)?),
            None => None,
        };
        let a1_str = match kn.args.get(1) {
            Some(v) => Some(self.val_as_string(v, &inner_locals)?),
            None => None,
        };

        let mut is_glass = false;
        let mut children_target = nv.to_string();

        match tag.as_str() {
            "vstack" | "column" => {
                let sp = self.prop_float_expr(kn, "spacing", 8.0, &inner_locals)?;
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_VSTACK)", indent, nv);
                let _ = writeln!(buf, "{}{}.spacing({})", indent, nv, sp);
            }
            "hstack" | "row" => {
                let sp = self.prop_float_expr(kn, "spacing", 8.0, &inner_locals)?;
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_HSTACK)", indent, nv);
                let _ = writeln!(buf, "{}{}.spacing({})", indent, nv, sp);
            }
            "zstack" | "box" => {
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_ZSTACK)", indent, nv);
            }
            "scroll" | "scrollview" => {
                let sp = self.prop_float_expr(kn, "spacing", 12.0, &inner_locals)?;
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_SCROLL)", indent, nv);
                let _ = writeln!(buf, "{}{}.spacing({})", indent, nv, sp);
            }
            "hscroll" => {
                let sp = self.prop_float_expr(kn, "spacing", 8.0, &inner_locals)?;
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_HSCROLL)", indent, nv);
                let _ = writeln!(buf, "{}{}.spacing({})", indent, nv, sp);
            }
            "grid" => {
                let cols = self.prop_int_expr(kn, "columns", 2, &inner_locals)?;
                let sp = self.prop_float_expr(kn, "spacing", 8.0, &inner_locals)?;
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_GRID)", indent, nv);
                let _ = writeln!(buf, "{}{}.columns = {}", indent, nv, cols);
                let _ = writeln!(buf, "{}{}.spacing({})", indent, nv, sp);
            }
            "card" => {
                let sp = self.prop_float_expr(kn, "spacing", 0.0, &inner_locals)?;
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_VSTACK)", indent, nv);
                let _ = writeln!(buf, "{}{}.spacing({}).background(\"card\").sectionCorners().clip(true).fillWidth()", indent, nv, sp);
            }
            "glass-card" | "glasscard" => {
                is_glass = true;
                let rad = self.prop_float_expr(kn, "radius", 20.0, &inner_locals)?;
                let preset = self.prop_str_expr(kn, "preset", "sheet", &inner_locals)?;
                let sp = self.prop_float_expr(kn, "spacing", 10.0, &inner_locals)?;
                let pad = self.prop_float_expr(kn, "padding", 16.0, &inner_locals)?;
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_VSTACK)", indent, nv);
                let _ = writeln!(buf, "{}val _pr = {}", indent, preset);
                let gpad = if Self::prop(kn, "glassPadding").is_some() {
                    self.prop_float_expr(kn, "glassPadding", 6.0, &inner_locals)?
                } else {
                    "((_pr == \"neutral\" or _pr == \"neutralActive\") ? 0.0f : 6.0f)".to_string()
                };
                let _ = writeln!(
                    buf,
                    "{}{}.spacing({}).padding({}).glass({}, _pr, {}, true)",
                    indent, nv, sp, pad, rad, gpad
                );
                if Self::prop(kn, "fillWidth").is_none() && Self::prop(kn, "width").is_none() {
                    let _ = writeln!(buf, "{}{}.fillWidth()", indent, nv);
                }
            }
            "glass-pill" | "glasspill" => {
                is_glass = true;
                let rad = self.prop_float_expr(kn, "radius", 999.0, &inner_locals)?;
                let preset = self.prop_str_expr(kn, "preset", "pill", &inner_locals)?;
                let sp = self.prop_float_expr(kn, "spacing", 10.0, &inner_locals)?;
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_HSTACK)", indent, nv);
                let _ = writeln!(buf, "{}val _pr = {}", indent, preset);
                let gpad = if Self::prop(kn, "glassPadding").is_some() {
                    self.prop_float_expr(kn, "glassPadding", 6.0, &inner_locals)?
                } else {
                    "((_pr == \"neutral\" or _pr == \"neutralActive\") ? 0.0f : 6.0f)".to_string()
                };
                let _ = writeln!(
                    buf,
                    "{}{}.spacing({}).alignCenter().paddingEdges(14.0f, 10.0f, 14.0f, 10.0f).glass({}, _pr, {}, true).pressScale(0.97f)",
                    indent, nv, sp, rad, gpad
                );
            }
            "section" => {
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_VSTACK)", indent, nv);
                let _ = writeln!(buf, "{}{}.spacing(0.0f).fillWidth()", indent, nv);
                let hdr = match &a0_str {
                    Some(s) => s.clone(),
                    None => self.prop_str_expr(kn, "header", "", &inner_locals)?,
                };
                if hdr != "\"\"" {
                    let _ = writeln!(buf, "{}val _hdr = RaisinNode(RaisinNode.KIND_TG_HEADER)", indent);
                    let _ = writeln!(buf, "{}_hdr.text = {}", indent, hdr);
                    let _ = writeln!(buf, "{}{}.add(_hdr)", indent, nv);
                }
                let _ = writeln!(buf, "{}val _card = RaisinNode(RaisinNode.KIND_VSTACK)", indent);
                let _ = writeln!(buf, "{}_card.spacing(0.0f).background(\"card\").sectionCorners().clip(true).fillWidth()", indent);
                children_target = "_card".to_string();
            }
            "text" => {
                let txt = match &a0_str {
                    Some(s) => s.clone(),
                    None => self.prop_str_expr(kn, "text", "", &inner_locals)?,
                };
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_TEXT)", indent, nv);
                let _ = writeln!(buf, "{}{}.text = {}", indent, nv, txt);
            }
            "animated-text" | "animatedtext" => {
                let txt = match &a0_str {
                    Some(s) => s.clone(),
                    None => self.prop_str_expr(kn, "text", "", &inner_locals)?,
                };
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_ANIMATED_TEXT)", indent, nv);
                let _ = writeln!(buf, "{}{}.text = {}", indent, nv, txt);
            }
            "image" | "icon" => {
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_IMAGE)", indent, nv);
                if let Some(KdlValue::String(bs)) = Self::prop(kn, "bitmap") {
                    if let Some(rest) = bs.strip_prefix('@') {
                        let lv = self.lookup_val_expr(rest, &inner_locals)?;
                        let _ = writeln!(buf, "{}{}.bitmapObj = {}.objVal", indent, nv, lv);
                    }
                }
                if let Some(iv) = Self::prop(kn, "icon") {
                    if let KdlValue::Int(n) = iv {
                        let _ = writeln!(buf, "{}{}.iconRes = {}", indent, nv, *n as i32);
                    } else {
                        let s = self.val_as_string(iv, &inner_locals)?;
                        let _ = writeln!(buf, "{}{}.iconName = {}", indent, nv, s);
                    }
                } else if let Some(s) = &a0_str {
                    let _ = writeln!(buf, "{}{}.iconName = {}", indent, nv, s);
                }
                if Self::prop(kn, "size").is_some() {
                    let sz = self.prop_float_expr(kn, "size", -1.0, &inner_locals)?;
                    let _ = writeln!(buf, "{}{}.frame({}, {})", indent, nv, sz, sz);
                }
            }
            "rect" => {
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_RECT)", indent, nv);
            }
            "circle" => {
                let sz = self.prop_float_expr(kn, "size", 32.0, &inner_locals)?;
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_CIRCLE)", indent, nv);
                let _ = writeln!(buf, "{}{}.frame({}, {})", indent, nv, sz, sz);
            }
            "header-fade" | "headerfade" => {
                self.needs.metrics = true;
                let target = match &a0_str {
                    Some(s) => s.clone(),
                    None => self.prop_str_expr(kn, "target", "mainScroll", &inner_locals)?,
                };
                let alpha = self.prop_int_expr(kn, "overlayAlpha", 52, &inner_locals)?;
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_HEADER_FADE)", indent, nv);
                let _ = writeln!(buf, "{}{}.slotViewName = {}", indent, nv, target);
                let _ = writeln!(buf, "{}{}.intVal = {}", indent, nv, alpha);
                let _ = writeln!(buf, "{}{}.fillWidth()", indent, nv);
                let h = if Self::prop(kn, "height").is_some() {
                    self.prop_float_expr(kn, "height", 94.0, &inner_locals)?
                } else {
                    "(RaisinMetrics.statusBarDp() + 94.0f)".to_string()
                };
                let _ = writeln!(buf, "{}{}.style.heightDp = {}", indent, nv, h);
            }
            "header" | "tg-header" | "tgheader" => {
                let txt = match &a0_str {
                    Some(s) => s.clone(),
                    None => self.prop_str_expr(kn, "text", "", &inner_locals)?,
                };
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_TG_HEADER)", indent, nv);
                let _ = writeln!(buf, "{}{}.text = {}", indent, nv, txt);
            }
            "gray-section" | "graysection" => {
                let txt = match &a0_str {
                    Some(s) => s.clone(),
                    None => self.prop_str_expr(kn, "text", "", &inner_locals)?,
                };
                let rt = self.prop_str_expr(kn, "right", "", &inner_locals)?;
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_GRAY_SECTION)", indent, nv);
                let _ = writeln!(buf, "{}{}.text = {}", indent, nv, txt);
                let _ = writeln!(buf, "{}{}.subtext = {}", indent, nv, rt);
            }
            "tg-footer" | "tgfooter" | "footer" => {
                let txt = match &a0_str {
                    Some(s) => s.clone(),
                    None => self.prop_str_expr(kn, "text", "", &inner_locals)?,
                };
                let flat = self.prop_bool_expr(kn, "flatShadow", false, &inner_locals)?;
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_TG_FOOTER)", indent, nv);
                let _ = writeln!(buf, "{}{}.text = {}", indent, nv, txt);
                let _ = writeln!(buf, "{}{}.checked = {}", indent, nv, flat);
            }
            "tg-shadow" | "tgshadow" | "shadow" => {
                let h = self.prop_float_expr(kn, "height", 12.0, &inner_locals)?;
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_TG_SHADOW)", indent, nv);
                let _ = writeln!(buf, "{}{}.style.heightDp = {}", indent, nv, h);
            }
            "slot" | "custom-view" | "native-view" => {
                let key = match &a0_str {
                    Some(s) => s.clone(),
                    None => self.prop_str_expr(kn, "name", "", &inner_locals)?,
                };
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_CUSTOM_VIEW)", indent, nv);
                let _ = writeln!(buf, "{}{}.slotViewName = {}", indent, nv, key);
                let _ = writeln!(buf, "{}{}.fillWidth()", indent, nv);
            }
            "divider" => {
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_DIVIDER)", indent, nv);
            }
            "divider-cell" | "dividercell" => {
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_DIVIDER_CELL)", indent, nv);
            }
            "spacer" => {
                let g = self.prop_float_expr(kn, "grow", 1.0, &inner_locals)?;
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_SPACER)", indent, nv);
                let _ = writeln!(buf, "{}{}.grow({})", indent, nv, g);
            }
            "avatar" => {
                let title = match &a0_str {
                    Some(s) => s.clone(),
                    None => "\"TG\"".to_string(),
                };
                let uid = self.prop_int_expr(kn, "uid", 0, &inner_locals)?;
                let sz = self.prop_float_expr(kn, "size", 44.0, &inner_locals)?;
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_AVATAR)", indent, nv);
                let _ = writeln!(buf, "{}{}.avatarTitle = {}", indent, nv, title);
                let _ = writeln!(buf, "{}{}.avatarId = ({}) as i64", indent, nv, uid);
                let _ = writeln!(buf, "{}{}.frame({}, {})", indent, nv, sz, sz);
            }
            "button" => {
                let title = match &a0_str {
                    Some(s) => s.clone(),
                    None => self.prop_str_expr(kn, "title", "", &inner_locals)?,
                };
                let filled = self.prop_bool_expr(kn, "filled", true, &inner_locals)?;
                let dest = self.prop_bool_expr(kn, "destructive", false, &inner_locals)?;
                let load = self.prop_bool_expr(kn, "loading", false, &inner_locals)?;
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_BUTTON)", indent, nv);
                let _ = writeln!(buf, "{}{}.text = {}", indent, nv, title);
                let _ = writeln!(buf, "{}{}.filled = {}", indent, nv, filled);
                let _ = writeln!(buf, "{}{}.destructive = {}", indent, nv, dest);
                let _ = writeln!(buf, "{}{}.loading = {}", indent, nv, load);
                if Self::prop(kn, "badge").is_some() {
                    let b = self.prop_int_expr(kn, "badge", 0, &inner_locals)?;
                    let _ = writeln!(buf, "{}{}.badge({})", indent, nv, b);
                }
                let _ = writeln!(buf, "{}{}.fillWidth()", indent, nv);
            }
            "tg-row" | "tgrow" => {
                let title = match &a0_str {
                    Some(s) => s.clone(),
                    None => self.prop_str_expr(kn, "title", "", &inner_locals)?,
                };
                let sub = match &a1_str {
                    Some(s) => s.clone(),
                    None => self.prop_str_expr(kn, "value", "", &inner_locals)?,
                };
                let div = self.prop_bool_expr(kn, "divider", true, &inner_locals)?;
                let dest = self.prop_bool_expr(kn, "destructive", false, &inner_locals)?;
                let ic = self.prop_int_expr(kn, "icon", 0, &inner_locals)?;
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_TG_ROW)", indent, nv);
                let _ = writeln!(buf, "{}{}.text = {}", indent, nv, title);
                let _ = writeln!(buf, "{}{}.subtext = {}", indent, nv, sub);
                let _ = writeln!(buf, "{}{}.divider = {}", indent, nv, div);
                let _ = writeln!(buf, "{}{}.destructive = {}", indent, nv, dest);
                let _ = writeln!(buf, "{}{}.iconRes = {}", indent, nv, ic);
            }
            "tg-switch" | "tg-switch-row" | "tgswitchrow" => {
                let title = match &a0_str {
                    Some(s) => s.clone(),
                    None => self.prop_str_expr(kn, "title", "", &inner_locals)?,
                };
                let sub = self.prop_str_expr(kn, "subtext", "", &inner_locals)?;
                let div = self.prop_bool_expr(kn, "divider", true, &inner_locals)?;
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_TG_SWITCH_ROW)", indent, nv);
                let _ = writeln!(buf, "{}{}.text = {}", indent, nv, title);
                let _ = writeln!(buf, "{}{}.subtext = {}", indent, nv, sub);
                let _ = writeln!(buf, "{}{}.divider = {}", indent, nv, div);
                if let Some(bs) = kn.prop_str("bind") {
                    let def = kn.prop_bool("checked").unwrap_or(false);
                    let _ = writeln!(buf, "{}{}.bind({})", indent, nv, manda_str(bs)?);
                    let _ = writeln!(buf, "{}{}.checked = store.getBool({}, {})", indent, nv, manda_str(bs)?, def);
                } else {
                    let chk = self.prop_bool_expr(kn, "checked", false, &inner_locals)?;
                    let _ = writeln!(buf, "{}{}.checked = {}", indent, nv, chk);
                }
            }
            "tg-setting" | "tg-setting-row" | "tgsettingrow" => {
                let title = match &a0_str {
                    Some(s) => s.clone(),
                    None => self.prop_str_expr(kn, "title", "", &inner_locals)?,
                };
                let sub = match &a1_str {
                    Some(s) => s.clone(),
                    None => self.prop_str_expr(kn, "value", "", &inner_locals)?,
                };
                let div = self.prop_bool_expr(kn, "divider", true, &inner_locals)?;
                let dest = self.prop_bool_expr(kn, "destructive", false, &inner_locals)?;
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_TG_SETTING_ROW)", indent, nv);
                let _ = writeln!(buf, "{}{}.text = {}", indent, nv, title);
                let _ = writeln!(buf, "{}{}.subtext = {}", indent, nv, sub);
                let _ = writeln!(buf, "{}{}.divider = {}", indent, nv, div);
                let _ = writeln!(buf, "{}{}.destructive = {}", indent, nv, dest);
            }
            "setting-cell" | "settingcell" => {
                let title = match &a0_str {
                    Some(s) => s.clone(),
                    None => self.prop_str_expr(kn, "title", "", &inner_locals)?,
                };
                let sub = match &a1_str {
                    Some(s) => s.clone(),
                    None => self.prop_str_expr(kn, "value", "", &inner_locals)?,
                };
                let ic = self.prop_int_expr(kn, "icon", 0, &inner_locals)?;
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_TG_ICON_SETTING)", indent, nv);
                let _ = writeln!(buf, "{}{}.text = {}", indent, nv, title);
                let _ = writeln!(buf, "{}{}.subtext = {}", indent, nv, sub);
                let _ = writeln!(buf, "{}{}.iconRes = {}", indent, nv, ic);
            }
            "header-settings" | "headersettings" => {
                let title = match &a0_str {
                    Some(s) => s.clone(),
                    None => self.prop_str_expr(kn, "title", "Raisin", &inner_locals)?,
                };
                let sub = match &a1_str {
                    Some(s) => s.clone(),
                    None => self.prop_str_expr(kn, "subtitle", "", &inner_locals)?,
                };
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_TG_BANNER)", indent, nv);
                let _ = writeln!(buf, "{}{}.text = {}", indent, nv, title);
                let _ = writeln!(buf, "{}{}.subtext = {}", indent, nv, sub);
            }
            "text-field" | "textfield" | "input" => {
                let ph = match &a0_str {
                    Some(s) => s.clone(),
                    None => self.prop_str_expr(kn, "placeholder", "", &inner_locals)?,
                };
                let plain = tag == "input" || kn.prop_str("variant") == Some("plain");
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_TEXT_FIELD)", indent, nv);
                let _ = writeln!(buf, "{}{}.style.plainInput = {}", indent, nv, plain);
                let _ = writeln!(buf, "{}{}.placeholder = {}", indent, nv, ph);
                if let Some(bs) = kn.prop_str("bind") {
                    let _ = writeln!(buf, "{}{}.bind({})", indent, nv, manda_str(bs)?);
                    let _ = writeln!(buf, "{}{}.text = store.getString({}, \"\")", indent, nv, manda_str(bs)?);
                } else {
                    let t = self.prop_str_expr(kn, "text", "", &inner_locals)?;
                    let _ = writeln!(buf, "{}{}.text = {}", indent, nv, t);
                }
                if Self::prop(kn, "onChange").is_some() {
                    let ev = self.prop_str_expr(kn, "onChange", "", &inner_locals)?;
                    let pl = self.prop_str_expr(kn, "payload", "", &inner_locals)?;
                    let _ = writeln!(buf, "{}{}.onChangeEmit({}, {})", indent, nv, ev, pl);
                }
                if !plain {
                    let _ = writeln!(buf, "{}{}.fillWidth()", indent, nv);
                }
            }
            "slider" => {
                let min_v = self.prop_float_expr(kn, "min", 0.0, &inner_locals)?;
                let max_v = self.prop_float_expr(kn, "max", 100.0, &inner_locals)?;
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_SLIDER)", indent, nv);
                let _ = writeln!(buf, "{}{}.minVal = {}", indent, nv, min_v);
                let _ = writeln!(buf, "{}{}.maxVal = {}", indent, nv, max_v);
                if let Some(bs) = kn.prop_str("bind") {
                    let _ = writeln!(buf, "{}{}.bind({})", indent, nv, manda_str(bs)?);
                    let _ = writeln!(buf, "{}{}.floatVal = store.getFloat({}, {}.minVal)", indent, nv, manda_str(bs)?, nv);
                } else {
                    let v = self.prop_float_expr(kn, "value", 0.0, &inner_locals)?;
                    let _ = writeln!(buf, "{}{}.floatVal = {}", indent, nv, v);
                }
                let _ = writeln!(buf, "{}{}.fillWidth()", indent, nv);
            }
            "progress" => {
                let wavy = self.prop_bool_expr(kn, "wavy", true, &inner_locals)?;
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_PROGRESS)", indent, nv);
                if let Some(bs) = kn.prop_str("bind") {
                    let _ = writeln!(buf, "{}{}.floatVal = store.getFloat({}, 0.5f)", indent, nv, manda_str(bs)?);
                } else {
                    let v = self.prop_float_expr(kn, "value", 0.5, &inner_locals)?;
                    let _ = writeln!(buf, "{}{}.floatVal = {}", indent, nv, v);
                }
                let _ = writeln!(buf, "{}{}.wavyProgress = {}", indent, nv, wavy);
                let _ = writeln!(buf, "{}{}.fillWidth()", indent, nv);
            }
            "wavy-seekbar" | "player-seekbar" | "wavyseekbar" => {
                let min_v = self.prop_float_expr(kn, "min", 0.0, &inner_locals)?;
                let max_v = self.prop_float_expr(kn, "max", 1.0, &inner_locals)?;
                let playing = self.prop_bool_expr(kn, "playing", true, &inner_locals)?;
                let compact = kn.prop_bool("compact").unwrap_or(false);
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_WAVY_SEEKBAR)", indent, nv);
                let _ = writeln!(buf, "{}{}.minVal = {}", indent, nv, min_v);
                let _ = writeln!(buf, "{}{}.maxVal = {}", indent, nv, max_v);
                if let Some(bs) = kn.prop_str("bind") {
                    let _ = writeln!(buf, "{}{}.bind({})", indent, nv, manda_str(bs)?);
                    let _ = writeln!(buf, "{}{}.floatVal = store.getFloat({}, 0.5f)", indent, nv, manda_str(bs)?);
                } else {
                    let v = self.prop_float_expr(kn, "value", 0.5, &inner_locals)?;
                    let _ = writeln!(buf, "{}{}.floatVal = {}", indent, nv, v);
                }
                let _ = writeln!(buf, "{}{}.checked = {}", indent, nv, playing);
                let _ = writeln!(buf, "{}{}.intVal = {}", indent, nv, if compact { 1 } else { 0 });
                let _ = writeln!(buf, "{}{}.fillWidth()", indent, nv);
            }
            "spinner" => {
                let wavy = self.prop_bool_expr(kn, "wavy", false, &inner_locals)?;
                let sz = self.prop_float_expr(kn, "size", 32.0, &inner_locals)?;
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_SPINNER)", indent, nv);
                let _ = writeln!(buf, "{}{}.wavyProgress = {}", indent, nv, wavy);
                let _ = writeln!(buf, "{}{}.frame({}, {})", indent, nv, sz, sz);
            }
            "tabs" | "segments" => {
                self.needs.array_list = true;
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_SEGMENTS)", indent, nv);
                let _ = writeln!(buf, "{}val _opts = ArrayList()", indent);
                for a in &kn.args {
                    let s = self.val_as_string(a, &inner_locals)?;
                    let _ = writeln!(buf, "{}_opts.add({})", indent, s);
                }
                let _ = writeln!(buf, "{}{}.options = _opts", indent, nv);
                if let Some(bs) = kn.prop_str("bind") {
                    let _ = writeln!(buf, "{}{}.bind({})", indent, nv, manda_str(bs)?);
                    let _ = writeln!(buf, "{}{}.intVal = store.getInt({}, 0)", indent, nv, manda_str(bs)?);
                } else {
                    let sel = self.prop_int_expr(kn, "selected", 0, &inner_locals)?;
                    let _ = writeln!(buf, "{}{}.intVal = {}", indent, nv, sel);
                }
            }
            _ => {
                let _ = writeln!(buf, "{}val {} = RaisinNode(RaisinNode.KIND_VSTACK)", indent, nv);
            }
        }

        self.emit_common_style(&mut buf, nv, &tag, is_glass, kn, indent, &inner_locals)?;

        for c in &kn.children {
            self.emit_child_stmt(&mut buf, c, &children_target, "add", indent, &inner_locals)?;
        }

        if tag == "section" {
            let _ = writeln!(buf, "{}{}.add(_card)", indent, nv);
            let ftr = self.prop_str_expr(kn, "footer", "", &inner_locals)?;
            if ftr != "\"\"" {
                let _ = writeln!(buf, "{}val _ftr = RaisinNode(RaisinNode.KIND_TG_FOOTER)", indent);
                let _ = writeln!(buf, "{}_ftr.text = {}", indent, ftr);
                let _ = writeln!(buf, "{}{}.add(_ftr)", indent, nv);
            }
        }

        let _ = writeln!(buf, "{}return {}", indent, nv);
        self.helpers[fn_id] = buf;
        Ok(fn_id)
    }

    fn emit_common_style(
        &mut self,
        buf: &mut String,
        nv: &str,
        tag: &str,
        is_glass: bool,
        kn: &KdlNode,
        indent: &str,
        locals: &[(String, String)],
    ) -> Result<(), String> {
        if Self::prop(kn, "id").is_some() {
            let s = self.prop_str_expr(kn, "id", "", locals)?;
            let _ = writeln!(buf, "{}{}.id({})", indent, nv, s);
        }
        if Self::prop(kn, "key").is_some() {
            let s = self.prop_str_expr(kn, "key", "", locals)?;
            let _ = writeln!(buf, "{}{}.key({})", indent, nv, s);
        }
        if Self::prop(kn, "font").is_some() {
            let s = self.prop_str_expr(kn, "font", "", locals)?;
            let _ = writeln!(buf, "{}{}.font({})", indent, nv, s);
        }
        if Self::prop(kn, "bold").is_some() {
            let b = self.prop_bool_expr(kn, "bold", false, locals)?;
            let _ = writeln!(buf, "{}{}.style.fontWeight = ({}) ? \"bold\" : \"regular\"", indent, nv, b);
        }
        if Self::prop(kn, "weight").is_some() {
            let s = self.prop_str_expr(kn, "weight", "", locals)?;
            let _ = writeln!(buf, "{}{}.style.fontWeight = {}", indent, nv, s);
        }
        if Self::prop(kn, "size").is_some()
            && matches!(tag, "text" | "animated-text" | "animatedtext" | "text-field" | "textfield" | "input")
        {
            let sz = self.prop_float_expr(kn, "size", 0.0, locals)?;
            let _ = writeln!(buf, "{}{}.style.fontSizeDp = {}", indent, nv, sz);
        }
        if Self::prop(kn, "lines").is_some() {
            let l = self.prop_int_expr(kn, "lines", 0, locals)?;
            let _ = writeln!(buf, "{}{}.style.lineLimit = {}", indent, nv, l);
        }
        if Self::prop(kn, "hintColor").is_some() {
            let s = self.prop_str_expr(kn, "hintColor", "", locals)?;
            let _ = writeln!(buf, "{}{}.style.hintColor = {}", indent, nv, s);
        }
        if Self::prop(kn, "shadowRadius").is_some() {
            let sr = self.prop_float_expr(kn, "shadowRadius", 0.0, locals)?;
            let dy = self.prop_float_expr(kn, "shadowDy", 2.0, locals)?;
            let sc = self.prop_str_expr(kn, "shadowColor", "#55000000", locals)?;
            let _ = writeln!(buf, "{}{}.style.textShadowRadiusDp = {}", indent, nv, sr);
            let _ = writeln!(buf, "{}{}.style.textShadowDyDp = {}", indent, nv, dy);
            let _ = writeln!(buf, "{}{}.style.textShadowColor = {}", indent, nv, sc);
        }
        if Self::prop(kn, "scaleType").is_some() {
            let s = self.prop_str_expr(kn, "scaleType", "", locals)?;
            let _ = writeln!(buf, "{}{}.style.scaleType = {}", indent, nv, s);
        }
        if Self::prop(kn, "color").is_some() {
            let s = self.prop_str_expr(kn, "color", "", locals)?;
            let _ = writeln!(buf, "{}{}.color({})", indent, nv, s);
        }
        if Self::prop(kn, "tint").is_some() {
            let s = self.prop_str_expr(kn, "tint", "", locals)?;
            let _ = writeln!(buf, "{}{}.tint({})", indent, nv, s);
        }
        if Self::prop(kn, "background").is_some() {
            let s = self.prop_str_expr(kn, "background", "", locals)?;
            let _ = writeln!(buf, "{}{}.background({})", indent, nv, s);
        } else if Self::prop(kn, "bg").is_some() {
            let s = self.prop_str_expr(kn, "bg", "", locals)?;
            let _ = writeln!(buf, "{}{}.background({})", indent, nv, s);
        }
        if Self::prop(kn, "gradient").is_some() {
            let g = self.prop_str_expr(kn, "gradient", "", locals)?;
            let gd = self.prop_str_expr(kn, "gradientDir", "tb", locals)?;
            let _ = writeln!(buf, "{}{}.style.bgGradient = {}", indent, nv, g);
            let _ = writeln!(buf, "{}{}.style.bgGradientDir = {}", indent, nv, gd);
        }
        if Self::prop(kn, "border").is_some() {
            let b = self.prop_str_expr(kn, "border", "", locals)?;
            let bw = self.prop_float_expr(kn, "borderWidth", 1.0, locals)?;
            let _ = writeln!(buf, "{}{}.style.borderToken = {}", indent, nv, b);
            let _ = writeln!(buf, "{}{}.style.borderWidthDp = {}", indent, nv, bw);
        }

        if Self::prop(kn, "padding").is_some() {
            let p = self.prop_float_expr(kn, "padding", 0.0, locals)?;
            let _ = writeln!(buf, "{}{}.padding({})", indent, nv, p);
        }
        if Self::prop(kn, "paddingH").is_some() {
            let ph = self.prop_float_expr(kn, "paddingH", 0.0, locals)?;
            let _ = writeln!(buf, "{}{}.style.padL = {}", indent, nv, ph);
            let _ = writeln!(buf, "{}{}.style.padR = {}", indent, nv, ph);
        }
        if Self::prop(kn, "paddingV").is_some() {
            let pv = self.prop_float_expr(kn, "paddingV", 0.0, locals)?;
            let _ = writeln!(buf, "{}{}.style.padT = {}", indent, nv, pv);
            let _ = writeln!(buf, "{}{}.style.padB = {}", indent, nv, pv);
        }
        for (pk, field) in [("padL", "padL"), ("padT", "padT"), ("padR", "padR"), ("padB", "padB")] {
            if Self::prop(kn, pk).is_some() {
                let v = self.prop_float_expr(kn, pk, 0.0, locals)?;
                let _ = writeln!(buf, "{}{}.style.{} = {}", indent, nv, field, v);
            }
        }

        if Self::prop(kn, "margin").is_some() {
            let m = self.prop_float_expr(kn, "margin", 0.0, locals)?;
            let _ = writeln!(buf, "{}{}.margin({})", indent, nv, m);
        }
        if Self::prop(kn, "marginH").is_some() {
            let mh = self.prop_float_expr(kn, "marginH", 0.0, locals)?;
            let _ = writeln!(buf, "{}{}.style.marL = {}", indent, nv, mh);
            let _ = writeln!(buf, "{}{}.style.marR = {}", indent, nv, mh);
        }
        if Self::prop(kn, "marginV").is_some() {
            let mv = self.prop_float_expr(kn, "marginV", 0.0, locals)?;
            let _ = writeln!(buf, "{}{}.style.marT = {}", indent, nv, mv);
            let _ = writeln!(buf, "{}{}.style.marB = {}", indent, nv, mv);
        }
        for (pk, field) in [("marL", "marL"), ("marT", "marT"), ("marR", "marR"), ("marB", "marB")] {
            if Self::prop(kn, pk).is_some() {
                let v = self.prop_float_expr(kn, pk, 0.0, locals)?;
                let _ = writeln!(buf, "{}{}.style.{} = {}", indent, nv, field, v);
            }
        }

        if Self::prop(kn, "radius").is_some() && !is_glass {
            let r = self.prop_float_expr(kn, "radius", 0.0, locals)?;
            let _ = writeln!(buf, "{}{}.cornerRadius({})", indent, nv, r);
        }
        if Self::prop(kn, "clip").is_some() {
            let b = self.prop_bool_expr(kn, "clip", false, locals)?;
            let _ = writeln!(buf, "{}{}.clip({})", indent, nv, b);
        }
        if Self::prop(kn, "clipToPadding").is_some() {
            let b = self.prop_bool_expr(kn, "clipToPadding", true, locals)?;
            let _ = writeln!(buf, "{}{}.style.hasClipToPadding = true", indent, nv);
            let _ = writeln!(buf, "{}{}.style.clipToPadding = {}", indent, nv, b);
        }
        if Self::prop(kn, "width").is_some() {
            let w = self.prop_float_expr(kn, "width", -2.0, locals)?;
            let _ = writeln!(buf, "{}{}.style.widthDp = {}", indent, nv, w);
        }
        if Self::prop(kn, "height").is_some() && tag != "header-fade" && tag != "headerfade" {
            let h = self.prop_float_expr(kn, "height", -2.0, locals)?;
            let _ = writeln!(buf, "{}{}.style.heightDp = {}", indent, nv, h);
        }
        if Self::prop(kn, "fillWidth").is_some() {
            let b = self.prop_bool_expr(kn, "fillWidth", false, locals)?;
            let _ = writeln!(buf, "{}{}.style.fillWidth = {}", indent, nv, b);
        }
        if Self::prop(kn, "fillHeight").is_some() {
            let b = self.prop_bool_expr(kn, "fillHeight", false, locals)?;
            let _ = writeln!(buf, "{}{}.style.fillHeight = {}", indent, nv, b);
        }
        if Self::prop(kn, "grow").is_some() {
            let g = self.prop_float_expr(kn, "grow", 1.0, locals)?;
            let _ = writeln!(buf, "{}{}.grow({})", indent, nv, g);
        }

        if let Some(KdlValue::String(gs)) = Self::prop(kn, "gravity") {
            let expr = self.gravity_expr(gs);
            if expr != "0" {
                let _ = writeln!(buf, "{}{}.style.gravity = {}", indent, nv, expr);
            }
        }
        if let Some(KdlValue::String(gs)) = Self::prop(kn, "layoutGravity") {
            let expr = self.gravity_expr(gs);
            if expr != "0" {
                let _ = writeln!(buf, "{}{}.style.layoutGravity = {}", indent, nv, expr);
            }
        }
        if let Some(KdlValue::String(al)) = Self::prop(kn, "align") {
            match al.as_str() {
                "center" => { let _ = writeln!(buf, "{}{}.alignCenter()", indent, nv); }
                "end" | "right" => { let _ = writeln!(buf, "{}{}.alignTrailing()", indent, nv); }
                "start" | "left" => { let _ = writeln!(buf, "{}{}.alignLeading()", indent, nv); }
                _ => {}
            }
        }
        if let Some(KdlValue::String(al)) = Self::prop(kn, "alignSelf") {
            match al.as_str() {
                "center" => {
                    self.needs.style = true;
                    let _ = writeln!(buf, "{}{}.style.alignSelf = RaisinStyle.ALIGN_CENTER", indent, nv);
                }
                "end" | "right" => {
                    self.needs.style = true;
                    let _ = writeln!(buf, "{}{}.style.alignSelf = RaisinStyle.ALIGN_END", indent, nv);
                }
                "start" | "left" => {
                    self.needs.style = true;
                    let _ = writeln!(buf, "{}{}.style.alignSelf = RaisinStyle.ALIGN_START", indent, nv);
                }
                _ => {}
            }
        }
        if let Some(KdlValue::String(ta)) = Self::prop(kn, "textAlign") {
            match ta.as_str() {
                "center" => { let _ = writeln!(buf, "{}{}.textAlignCenter()", indent, nv); }
                "end" | "right" => { let _ = writeln!(buf, "{}{}.textAlignEnd()", indent, nv); }
                _ => {}
            }
        }
        if Self::prop(kn, "opacity").is_some() {
            let v = self.prop_float_expr(kn, "opacity", 1.0, locals)?;
            let _ = writeln!(buf, "{}{}.style.opacity = {}", indent, nv, v);
        }
        if Self::prop(kn, "pressScale").is_some() {
            let v = self.prop_float_expr(kn, "pressScale", 0.0, locals)?;
            let _ = writeln!(buf, "{}{}.style.pressScale = {}", indent, nv, v);
        }
        if Self::prop(kn, "clickable").is_some() {
            let b = self.prop_bool_expr(kn, "clickable", false, locals)?;
            let _ = writeln!(buf, "{}{}.style.clickable = {}", indent, nv, b);
        }
        if Self::prop(kn, "hidden").is_some() {
            let b = self.prop_bool_expr(kn, "hidden", false, locals)?;
            let _ = writeln!(buf, "{}{}.style.hidden = {}", indent, nv, b);
        } else if Self::prop(kn, "visible").is_some() {
            let b = self.prop_bool_expr(kn, "visible", true, locals)?;
            let _ = writeln!(buf, "{}{}.style.hidden = not ({})", indent, nv, b);
        }
        if Self::prop(kn, "transition").is_some() {
            let s = self.prop_str_expr(kn, "transition", "", locals)?;
            let _ = writeln!(buf, "{}{}.transition({})", indent, nv, s);
        }
        if Self::prop(kn, "spring").is_some() {
            let s = self.prop_str_expr(kn, "spring", "", locals)?;
            let _ = writeln!(buf, "{}{}.style.springPreset = {}", indent, nv, s);
        }
        if Self::prop(kn, "stagger").is_some() {
            let v = self.prop_int_expr(kn, "stagger", 0, locals)?;
            let _ = writeln!(buf, "{}{}.stagger({})", indent, nv, v);
        }
        if Self::prop(kn, "animDuration").is_some() {
            let v = self.prop_int_expr(kn, "animDuration", 0, locals)?;
            let _ = writeln!(buf, "{}{}.style.animDurationMs = {}", indent, nv, v);
        }

        let tap_raw = Self::prop(kn, "onTap").or_else(|| Self::prop(kn, "emit"));
        if let Some(tv) = tap_raw {
            if let KdlValue::String(ts) = tv {
                if let Some(slot) = ts.strip_prefix("inc:") {
                    self.needs.action = true;
                    let _ = writeln!(buf, "{}{}.onTapAction = RaisinAction.increment({}, 1)", indent, nv, manda_str(slot)?);
                } else if let Some(slot) = ts.strip_prefix("toggle:") {
                    self.needs.action = true;
                    let _ = writeln!(buf, "{}{}.onTapAction = RaisinAction.toggle({})", indent, nv, manda_str(slot)?);
                } else {
                    let ev = self.string_expr(ts, locals)?;
                    let pl = self.prop_str_expr(kn, "payload", "", locals)?;
                    let _ = writeln!(buf, "{}{}.onTapEmit({}, {})", indent, nv, ev, pl);
                }
            }
        }
        Ok(())
    }
}

fn float_lit(f: f32) -> String {
    let mut s = format!("{}", f);
    if !s.contains('.') {
        s.push_str(".0");
    }
    s.push('f');
    s
}

fn double_lit(v: &KdlValue) -> String {
    match v {
        KdlValue::Int(n) => format!("{}.0", n),
        KdlValue::Float(f) => {
            let mut s = format!("{}", f);
            if !s.contains('.') {
                s.push_str(".0");
            }
            s
        }
        KdlValue::Bool(b) => if *b { "1.0" } else { "0.0" }.to_string(),
        KdlValue::String(s) => s.trim().parse::<f64>().map(|d| {
            let mut o = format!("{}", d);
            if !o.contains('.') {
                o.push_str(".0");
            }
            o
        }).unwrap_or_else(|_| "0.0".to_string()),
        KdlValue::Null => "0.0".to_string(),
    }
}

/// Emit direct `RaisinNode` builder methods (`initStore`, `buildTree`, `treeBuilder`) for `info`.
pub fn emit_direct(info: &Info, module: &str) -> Result<DirectOutput, String> {
    let mut em = Emitter::new();
    let mut out = String::new();

    out.push_str("    static sync fn initStore(store: RaisinStore) -> void:\n");
    out.push_str("        guard store != null else: return\n");
    if info.state_entries.is_empty() {
        out.push_str("        val _ = 0\n");
    } else {
        em.needs.value = true;
        for (k, v) in &info.state_entries {
            let _ = writeln!(
                out,
                "        store.setInitial({}, {})",
                manda_str(k)?,
                value_expr(v)?
            );
        }
    }
    out.push('\n');

    em.needs.array_list = true;
    let mut root_body = String::new();
    for r in &info.root_nodes {
        em.emit_child_stmt(&mut root_body, r, "_built", "add", "        ", &[])?;
    }

    out.push_str("    static sync fn buildTree(store: RaisinStore) -> RaisinNode:\n");
    out.push_str("        val _built = ArrayList()\n");
    out.push_str(&root_body);
    out.push_str("        if _built.size() == 1:\n");
    out.push_str("            return _built.get(0) as? RaisinNode\n");
    out.push_str("        val _root = RaisinNode(RaisinNode.KIND_VSTACK)\n");
    out.push_str("        for _ri in 0.._built.size():\n");
    out.push_str("            _root.add(_built.get(_ri) as? RaisinNode)\n");
    out.push_str("        return _root\n\n");

    let builder_cls = format!("_{}TreeBuilder", module);
    let _ = writeln!(out, "    static sync fn treeBuilder() -> RaisinTreeBuilder:");
    let _ = writeln!(out, "        return {}()", builder_cls);

    for h in &em.helpers {
        out.push('\n');
        out.push_str(h);
    }

    Ok(DirectOutput {
        needs: em.needs,
        methods_code: out,
        node_count: em.node_count,
    })
}
