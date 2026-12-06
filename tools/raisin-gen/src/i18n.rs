//! KDL 2.0 localization compiler (`locales` in `raisin.kdl`) + optional Elyx JSON export.
//!
//! Reads a directory of `*.kdl` locale files (`strings_en.kdl`, `strings_ru.kdl`, ...) or a single
//! multi-locale `.kdl` file and emits:
//! 1. A deterministic GrapeLang `.manda` module (`object <Module>`) with:
//!    - `register()` registering all strings & plurals into `RaisinI18n` (zero runtime KDL parsing)
//!    - typed getter / formatter / pluralizer methods for every localization key
//! 2. Optional Elyx-compatible `strings_<lang>.json` files (`elyx-out="..."`) so `metainfo.yml`
//!    and Python `from elyx import strings` share the exact same single source of truth.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};

use crate::emit::manda_str;
use crate::kdl::{KdlDocument, KdlNode, KdlValue};

pub struct LocaleJob {
    pub input: PathBuf,
    pub out: PathBuf,
    pub module: String,
    pub package: String,
    pub raisin_package: String,
    pub fallback: String,
    pub elyx_out: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Entry {
    Text(String),
    Plural([String; 3]),
}

fn normalize_locale(raw: &str) -> String {
    let t = raw.trim().to_ascii_lowercase();
    if t.is_empty() {
        return "en".to_string();
    }
    let cut = t
        .find(|c| c == '-' || c == '_')
        .unwrap_or(t.len());
    let code = &t[..cut];
    if code.is_empty() {
        "en".to_string()
    } else {
        code.to_string()
    }
}

fn locale_from_path(path: &Path, fallback: &str) -> String {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    if let Some(idx) = stem.rfind('_') {
        let tail = &stem[idx + 1..];
        if !tail.is_empty() {
            return normalize_locale(tail);
        }
    }
    normalize_locale(fallback)
}

fn val_text(v: &KdlValue) -> String {
    match v {
        KdlValue::String(s) => s.clone(),
        KdlValue::Int(n) => n.to_string(),
        KdlValue::Float(f) => f.to_string(),
        KdlValue::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        KdlValue::Null => String::new(),
    }
}

fn collect_nodes(
    nodes: &[KdlNode],
    default_locale: &str,
    prefix: &str,
    catalog: &mut BTreeMap<String, BTreeMap<String, Entry>>,
) {
    for node in nodes {
        let name = node.name.as_str();
        if (name == "locale" || name == "lang") && prefix.is_empty() {
            let sub_loc = node
                .args
                .first()
                .map(val_text)
                .or_else(|| node.prop_str("code").map(str::to_string))
                .unwrap_or_else(|| default_locale.to_string());
            let norm = normalize_locale(&sub_loc);
            collect_nodes(&node.children, &norm, "", catalog);
            continue;
        }
        let full_key = if prefix.is_empty() {
            name.to_string()
        } else {
            format!("{}.{}", prefix, name)
        };
        if node.args.len() >= 2 {
            let f0 = val_text(&node.args[0]);
            let f1 = val_text(&node.args[1]);
            let f2 = node.args.get(2).map(val_text).unwrap_or_else(|| f1.clone());
            catalog
                .entry(default_locale.to_string())
                .or_default()
                .insert(full_key, Entry::Plural([f0, f1, f2]));
        } else if node.args.len() == 1 {
            let txt = val_text(&node.args[0]);
            catalog
                .entry(default_locale.to_string())
                .or_default()
                .insert(full_key, Entry::Text(txt));
        } else if !node.children.is_empty() {
            collect_nodes(&node.children, default_locale, &full_key, catalog);
        }
    }
}

/// Extract ordered unique `{placeholder}` names from a template string.
fn extract_placeholders(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            if let Some(rel) = s[i + 1..].find('}') {
                let name = s[i + 1..i + 1 + rel].trim();
                if !name.is_empty()
                    && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    && name
                        .chars()
                        .next()
                        .map(|c| c.is_ascii_alphabetic() || c == '_')
                        .unwrap_or(false)
                    && !out.iter().any(|x| x == name)
                {
                    out.push(name.to_string());
                }
                i += 1 + rel + 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

fn camel_ident(key: &str) -> String {
    let mut out = String::new();
    let mut up = false;
    for ch in key.chars() {
        if ch.is_ascii_alphanumeric() {
            if out.is_empty() {
                if ch.is_ascii_digit() {
                    out.push('k');
                }
                out.push(ch.to_ascii_lowercase());
            } else if up {
                out.push(ch.to_ascii_uppercase());
            } else {
                out.push(ch);
            }
            up = false;
        } else {
            up = true;
        }
    }
    if out.is_empty() {
        "key".to_string()
    } else if matches!(
        out.as_str(),
        "register" | "get" | "t" | "pluralize" | "sync" | "val" | "let" | "fn" | "class" | "object" | "return" | "if" | "else" | "for" | "while" | "when" | "import" | "module" | "true" | "false" | "null" | "self" | "super"
    ) {
        format!("str_{}", out)
    } else {
        out
    }
}

fn const_ident(key: &str) -> String {
    let mut out = String::new();
    let mut prev_us = false;
    for ch in key.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_uppercase());
            prev_us = false;
        } else if !prev_us && !out.is_empty() {
            out.push('_');
            prev_us = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    if out.is_empty() {
        "KEY".to_string()
    } else {
        out
    }
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn render_elyx_json(entries: &BTreeMap<String, Entry>) -> String {
    let mut out = String::new();
    out.push_str("{\n");
    let total = entries.len();
    for (idx, (k, v)) in entries.iter().enumerate() {
        out.push_str("  ");
        out.push_str(&json_escape(k));
        out.push_str(": ");
        match v {
            Entry::Text(s) => out.push_str(&json_escape(s)),
            Entry::Plural(forms) => {
                out.push('[');
                out.push_str(&json_escape(&forms[0]));
                out.push_str(", ");
                out.push_str(&json_escape(&forms[1]));
                out.push_str(", ");
                out.push_str(&json_escape(&forms[2]));
                out.push(']');
            }
        }
        if idx + 1 < total {
            out.push(',');
        }
        out.push('\n');
    }
    out.push_str("}\n");
    out
}

fn fnv1a_bytes(chunks: &[(&str, &str)]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for (name, body) in chunks {
        for &b in name.as_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x100000001b3);
        for &b in body.as_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    h
}

pub fn run_locale_job(job: &LocaleJob, check: bool, quiet: bool) -> Result<bool, String> {
    let mut files: Vec<PathBuf> = Vec::new();
    if job.input.is_dir() {
        for entry in fs::read_dir(&job.input)
            .map_err(|e| format!("cannot read locales dir '{}': {}", job.input.display(), e))?
        {
            let p = entry.map_err(|e| e.to_string())?.path();
            if p.is_file() && p.extension().and_then(|s| s.to_str()) == Some("kdl") {
                files.push(p);
            }
        }
        files.sort();
    } else if job.input.is_file() {
        files.push(job.input.clone());
    } else {
        return Err(format!("locales path not found: '{}'", job.input.display()));
    }
    if files.is_empty() {
        return Err(format!("no .kdl locale files found in '{}'", job.input.display()));
    }

    let fallback = normalize_locale(&job.fallback);
    let mut catalog: BTreeMap<String, BTreeMap<String, Entry>> = BTreeMap::new();
    let mut raw_sources: Vec<(String, String)> = Vec::new();

    for f in &files {
        let src = fs::read_to_string(f)
            .map_err(|e| format!("cannot read '{}': {}", f.display(), e))?;
        let doc = KdlDocument::parse(&src)
            .map_err(|e| format!("KDL parse error in '{}': {}", f.display(), e))?;
        let loc = locale_from_path(f, &fallback);
        collect_nodes(&doc.nodes, &loc, "", &mut catalog);
        let fname = f
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("locale.kdl")
            .to_string();
        raw_sources.push((fname, src));
    }

    if catalog.is_empty() {
        return Err(format!("no localization keys found in '{}'", job.input.display()));
    }

    // Collect union of all keys and warn on missing translations relative to fallback
    let mut all_keys: BTreeSet<String> = BTreeSet::new();
    for entries in catalog.values() {
        for k in entries.keys() {
            all_keys.insert(k.clone());
        }
    }
    if !quiet {
        if let Some(fb_map) = catalog.get(&fallback) {
            for (loc, map) in &catalog {
                if loc == &fallback {
                    continue;
                }
                let missing: Vec<&String> = fb_map.keys().filter(|k| !map.contains_key(*k)).collect();
                if !missing.is_empty() {
                    eprintln!(
                        "[raisin-gen] warn: locale '{}' is missing {} key(s) from '{}': {}",
                        loc,
                        missing.len(),
                        fallback,
                        missing.iter().take(5).map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
                    );
                }
            }
        }
    }

    let hash_refs: Vec<(&str, &str)> = raw_sources
        .iter()
        .map(|(n, s)| (n.as_str(), s.as_str()))
        .collect();
    let hash = fnv1a_bytes(&hash_refs);

    // Determine whether we need HashMap import (for >= 4 placeholder formatters)
    let mut need_hashmap = false;
    let mut key_meta: Vec<(String, bool, Vec<String>)> = Vec::new();
    for k in &all_keys {
        let sample = catalog
            .get(&fallback)
            .and_then(|m| m.get(k))
            .or_else(|| catalog.values().find_map(|m| m.get(k)));
        match sample {
            Some(Entry::Plural(_)) => key_meta.push((k.clone(), true, Vec::new())),
            Some(Entry::Text(txt)) => {
                let phs = extract_placeholders(txt);
                if phs.len() > 3 {
                    need_hashmap = true;
                }
                key_meta.push((k.clone(), false, phs));
            }
            None => {}
        }
    }

    // Generate deterministic GrapeLang (.manda) module
    let mut out = String::new();
    let _ = writeln!(out, "// AUTO-GENERATED BY raisin-gen (locales) - DO NOT EDIT");
    let _ = writeln!(
        out,
        "// locales={} keys={} fallback={} hash=0x{:016x}",
        catalog.len(),
        all_keys.len(),
        fallback,
        hash
    );
    let _ = writeln!(out, "module {} alias {}", job.module, job.package);
    let _ = writeln!(out);
    if need_hashmap {
        let _ = writeln!(out, "import java.util.HashMap");
    }
    let _ = writeln!(out, "from {} import RaisinI18n", job.raisin_package);
    let _ = writeln!(out);
    let _ = writeln!(out, "object {}:", job.module);
    let _ = writeln!(out, "    static registered: bool = false");
    let _ = writeln!(out);

    // Key constants (sorted, collision-safe)
    let mut seen_consts: BTreeSet<String> = BTreeSet::new();
    for (k, _, _) in &key_meta {
        let cn = format!("KEY_{}", const_ident(k));
        if seen_consts.insert(cn.clone()) {
            let _ = writeln!(out, "    const {}: String = {}", cn, manda_str(k)?);
        }
    }
    let _ = writeln!(out);

    // Split per-locale registration into helper methods so Dalvik register count stays tiny
    let _ = writeln!(out, "    static sync fn register() -> void:");
    let _ = writeln!(out, "        if registered:");
    let _ = writeln!(out, "            return");
    let _ = writeln!(out, "        registered = true");
    let _ = writeln!(out, "        RaisinI18n.setFallbackLocale({})", manda_str(&fallback)?);
    for loc in catalog.keys() {
        let _ = writeln!(out, "        _reg_{}()", camel_ident(loc));
    }
    let _ = writeln!(out);

    for (loc, entries) in &catalog {
        let _ = writeln!(out, "    static sync fn _reg_{}() -> void:", camel_ident(loc));
        let loc_lit = manda_str(loc)?;
        for (k, entry) in entries {
            let k_lit = manda_str(k)?;
            match entry {
                Entry::Text(v) => {
                    let _ = writeln!(out, "        RaisinI18n.put({}, {}, {})", loc_lit, k_lit, manda_str(v)?);
                }
                Entry::Plural(forms) => {
                    let _ = writeln!(
                        out,
                        "        RaisinI18n.putPlural({}, {}, {}, {}, {})",
                        loc_lit,
                        k_lit,
                        manda_str(&forms[0])?,
                        manda_str(&forms[1])?,
                        manda_str(&forms[2])?
                    );
                }
            }
        }
        let _ = writeln!(out);
    }

    let _ = writeln!(out, "    static sync fn get(key: String) -> String:");
    let _ = writeln!(out, "        register()");
    let _ = writeln!(out, "        return RaisinI18n.t(key)");
    let _ = writeln!(out);
    let _ = writeln!(out, "    static sync fn pluralize(count: i32, key: String) -> String:");
    let _ = writeln!(out, "        register()");
    let _ = writeln!(out, "        return RaisinI18n.pluralize(count, key)");
    let _ = writeln!(out);

    // Typed accessor methods
    let mut seen_methods: BTreeSet<String> = BTreeSet::new();
    for (k, is_plural, phs) in &key_meta {
        let base_m = camel_ident(k);
        let mut mname = base_m.clone();
        let mut suf = 2usize;
        while !seen_methods.insert(mname.clone()) {
            mname = format!("{}_{}", base_m, suf);
            suf += 1;
        }
        let k_lit = manda_str(k)?;
        if *is_plural {
            let _ = writeln!(out, "    static sync fn {}(count: i32) -> String:", mname);
            let _ = writeln!(out, "        register()");
            let _ = writeln!(out, "        return RaisinI18n.pluralize(count, {})", k_lit);
        } else if phs.is_empty() {
            let _ = writeln!(out, "    static sync fn {}() -> String:", mname);
            let _ = writeln!(out, "        register()");
            let _ = writeln!(out, "        return RaisinI18n.t({})", k_lit);
        } else if phs.len() == 1 {
            let p0 = &phs[0];
            let _ = writeln!(out, "    static sync fn {}({}: String) -> String:", mname, p0);
            let _ = writeln!(out, "        register()");
            let _ = writeln!(out, "        return RaisinI18n.fmt1({}, {}, {})", k_lit, manda_str(p0)?, p0);
        } else if phs.len() == 2 {
            let (p0, p1) = (&phs[0], &phs[1]);
            let _ = writeln!(out, "    static sync fn {}({}: String, {}: String) -> String:", mname, p0, p1);
            let _ = writeln!(out, "        register()");
            let _ = writeln!(
                out,
                "        return RaisinI18n.fmt2({}, {}, {}, {}, {})",
                k_lit,
                manda_str(p0)?,
                p0,
                manda_str(p1)?,
                p1
            );
        } else if phs.len() == 3 {
            let (p0, p1, p2) = (&phs[0], &phs[1], &phs[2]);
            let _ = writeln!(
                out,
                "    static sync fn {}({}: String, {}: String, {}: String) -> String:",
                mname, p0, p1, p2
            );
            let _ = writeln!(out, "        register()");
            let _ = writeln!(
                out,
                "        return RaisinI18n.fmt3({}, {}, {}, {}, {}, {}, {})",
                k_lit,
                manda_str(p0)?,
                p0,
                manda_str(p1)?,
                p1,
                manda_str(p2)?,
                p2
            );
        } else {
            let sig = phs
                .iter()
                .map(|p| format!("{}: String", p))
                .collect::<Vec<_>>()
                .join(", ");
            let _ = writeln!(out, "    static sync fn {}({}) -> String:", mname, sig);
            let _ = writeln!(out, "        register()");
            let _ = writeln!(out, "        val m = HashMap()");
            for p in phs {
                let _ = writeln!(out, "        m.put({}, {})", manda_str(p)?, p);
            }
            let _ = writeln!(out, "        return RaisinI18n.fmtMap({}, m)", k_lit);
        }
    }

    let mut all_fresh = write_if_changed(&job.out, &out, check, quiet, &format!(
        "({} locale(s), {} key(s))",
        catalog.len(),
        all_keys.len()
    ))?;

    // Optional Elyx-compatible JSON locale export (`strings_<lang>.json`)
    if let Some(ref elyx_dir) = job.elyx_out {
        for (loc, entries) in &catalog {
            let json_path = elyx_dir.join(format!("strings_{}.json", loc));
            let json_text = render_elyx_json(entries);
            let fresh = write_if_changed(
                &json_path,
                &json_text,
                check,
                quiet,
                &format!("(elyx locale '{}', {} key(s))", loc, entries.len()),
            )?;
            all_fresh &= fresh;
        }
    }

    Ok(all_fresh)
}

fn write_if_changed(
    path: &Path,
    content: &str,
    check: bool,
    quiet: bool,
    detail: &str,
) -> Result<bool, String> {
    let existing = fs::read_to_string(path).ok();
    let fresh = existing.as_deref() == Some(content);
    if check {
        if !fresh {
            eprintln!("[raisin-gen] STALE {}", path.display());
        }
        return Ok(fresh);
    }
    if fresh {
        if !quiet {
            println!("[raisin-gen] up-to-date {}", path.display());
        }
        return Ok(true);
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("mkdir '{}': {}", parent.display(), e))?;
        }
    }
    fs::write(path, content.as_bytes())
        .map_err(|e| format!("write '{}': {}", path.display(), e))?;
    if !quiet {
        println!("[raisin-gen] wrote {} {}", path.display(), detail);
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_flat_and_nested_kdl_locales() {
        let en = KdlDocument::parse(
            "title \"Weather\"\ngreeting \"Hello, {name}!\"\ndays \"day\" \"days\"\n",
        )
        .unwrap();
        let ru = KdlDocument::parse(
            "locale \"ru\" {\n  title \"Погода\"\n  greeting \"Привет, {name}!\"\n  days \"день\" \"дня\" \"дней\"\n}\n",
        )
        .unwrap();
        let mut cat = BTreeMap::new();
        collect_nodes(&en.nodes, "en", "", &mut cat);
        collect_nodes(&ru.nodes, "en", "", &mut cat);
        assert_eq!(cat["en"]["title"], Entry::Text("Weather".to_string()));
        assert_eq!(cat["ru"]["title"], Entry::Text("Погода".to_string()));
        assert_eq!(
            cat["ru"]["days"],
            Entry::Plural(["день".into(), "дня".into(), "дней".into()])
        );
        assert_eq!(extract_placeholders("Hello, {name}! ({count})"), vec!["name", "count"]);
    }
}
