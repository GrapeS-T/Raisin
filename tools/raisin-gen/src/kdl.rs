//! Zero-dependency KDL 2.0 parser and canonical serializer for MandaLang.
//!
//! Used across MandaLang for:
//! - Incremental build caches (`.manda_cache/cache.kdl`)
//! - Project/workspace manifests (`manda.kdl`)
//! - Structured KDL external stubs (`*.kdl`)
//! - Diagnostic & specification serialization

use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum KdlValue {
    String(String),
    Int(i64),
    Float(f64),
    Bool(bool),
    Null,
}

#[derive(Debug, Clone, PartialEq)]
pub struct KdlNode {
    pub name: String,
    pub args: Vec<KdlValue>,
    pub props: Vec<(String, KdlValue)>,
    pub children: Vec<KdlNode>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct KdlDocument {
    pub nodes: Vec<KdlNode>,
}

impl KdlValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            KdlValue::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            KdlValue::Int(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            KdlValue::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn write_kdl(&self, out: &mut String) {
        match self {
            KdlValue::String(s) => write_kdl_string(s, out),
            KdlValue::Int(n) => {
                use std::fmt::Write;
                let _ = write!(out, "{}", n);
            }
            KdlValue::Float(f) => {
                if f.is_nan() {
                    out.push_str("#nan");
                } else if f.is_infinite() {
                    if f.is_sign_positive() {
                        out.push_str("#inf");
                    } else {
                        out.push_str("#-inf");
                    }
                } else {
                    let s = format!("{}", f);
                    out.push_str(&s);
                    if !s.contains('.') && !s.contains('e') && !s.contains('E') {
                        out.push_str(".0");
                    }
                }
            }
            KdlValue::Bool(true) => out.push_str("#true"),
            KdlValue::Bool(false) => out.push_str("#false"),
            KdlValue::Null => out.push_str("#null"),
        }
    }
}

impl KdlNode {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            args: Vec::new(),
            props: Vec::new(),
            children: Vec::new(),
        }
    }

    #[allow(dead_code)]
    pub fn with_arg(mut self, val: KdlValue) -> Self {
        self.args.push(val);
        self
    }

    pub fn with_str_arg(mut self, val: impl Into<String>) -> Self {
        self.args.push(KdlValue::String(val.into()));
        self
    }

    pub fn with_prop(mut self, key: impl Into<String>, val: KdlValue) -> Self {
        self.props.push((key.into(), val));
        self
    }

    pub fn with_child(mut self, child: KdlNode) -> Self {
        self.children.push(child);
        self
    }

    #[allow(dead_code)]
    pub fn arg(&self, idx: usize) -> Option<&KdlValue> {
        self.args.get(idx)
    }

    pub fn arg_str(&self, idx: usize) -> Option<&str> {
        self.args.get(idx).and_then(|v| v.as_str())
    }

    pub fn prop(&self, key: &str) -> Option<&KdlValue> {
        self.props
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
    }

    pub fn prop_str(&self, key: &str) -> Option<&str> {
        self.prop(key).and_then(|v| v.as_str())
    }

    pub fn prop_i64(&self, key: &str) -> Option<i64> {
        self.prop(key).and_then(|v| v.as_i64())
    }

    pub fn prop_bool(&self, key: &str) -> Option<bool> {
        self.prop(key).and_then(|v| v.as_bool())
    }

    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a KdlNode> {
        self.children.iter().filter(move |c| c.name == name)
    }

    pub fn write_kdl(&self, out: &mut String, indent: usize) {
        for _ in 0..indent {
            out.push_str("    ");
        }
        write_kdl_ident(&self.name, out);
        for arg in &self.args {
            out.push(' ');
            arg.write_kdl(out);
        }
        for (k, v) in &self.props {
            out.push(' ');
            write_kdl_ident(k, out);
            out.push('=');
            v.write_kdl(out);
        }
        if !self.children.is_empty() {
            out.push_str(" {\n");
            for child in &self.children {
                child.write_kdl(out, indent + 1);
            }
            for _ in 0..indent {
                out.push_str("    ");
            }
            out.push('}');
        }
        out.push('\n');
    }
}

impl KdlDocument {
    pub fn new() -> Self {
        Self { nodes: Vec::new() }
    }

    pub fn push(&mut self, node: KdlNode) {
        self.nodes.push(node);
    }

    pub fn first(&self, name: &str) -> Option<&KdlNode> {
        self.nodes.iter().find(|n| n.name == name)
    }

    pub fn nodes_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a KdlNode> {
        self.nodes.iter().filter(move |n| n.name == name)
    }

    pub fn to_kdl_string(&self) -> String {
        let mut out = String::with_capacity(self.nodes.len() * 64);
        for node in &self.nodes {
            node.write_kdl(&mut out, 0);
        }
        out
    }

    pub fn parse(src: &str) -> Result<Self, String> {
        let mut p = KdlParser::new(src);
        p.parse_document()
    }
}

impl fmt::Display for KdlDocument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_kdl_string())
    }
}

fn is_bare_ident_char(b: u8) -> bool {
    !b.is_ascii_control()
        && !matches!(
            b,
            b' ' | b'\t' | b'\r' | b'\n' | b'\\' | b'/' | b'(' | b')' | b'{' | b'}' | b'['
                | b']' | b';' | b'"' | b'#' | b'='
        )
}

fn is_valid_bare_ident(s: &str) -> bool {
    if s.is_empty() || matches!(s, "true" | "false" | "null" | "inf" | "-inf" | "nan") {
        return false;
    }
    let bytes = s.as_bytes();
    if bytes[0].is_ascii_digit() {
        return false;
    }
    if (bytes[0] == b'-' || bytes[0] == b'+' || bytes[0] == b'.')
        && bytes.get(1).is_some_and(|b| b.is_ascii_digit())
    {
        return false;
    }
    bytes.iter().all(|&b| is_bare_ident_char(b))
}

fn write_kdl_ident(s: &str, out: &mut String) {
    if is_valid_bare_ident(s) {
        out.push_str(s);
    } else {
        write_kdl_string(s, out);
    }
}

pub fn write_kdl_string(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write;
                let _ = write!(out, "\\u{{{:x}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

struct KdlParser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    line: usize,
}

impl<'a> KdlParser<'a> {
    fn new(src: &'a str) -> Self {
        let mut pos = 0;
        if src.as_bytes().starts_with(&[0xEF, 0xBB, 0xBF]) {
            pos = 3; // UTF-8 BOM
        }
        Self {
            src,
            bytes: src.as_bytes(),
            pos,
            line: 1,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn peek2(&self) -> Option<u8> {
        self.bytes.get(self.pos + 1).copied()
    }

    fn advance(&mut self) -> Option<u8> {
        let b = self.bytes.get(self.pos).copied()?;
        self.pos += 1;
        if b == b'\n' {
            self.line += 1;
        }
        Some(b)
    }

    fn skip_block_comment(&mut self) -> Result<(), String> {
        // assumes positioned at "/*"
        self.pos += 2;
        let mut depth = 1usize;
        while self.pos < self.bytes.len() && depth > 0 {
            if self.peek() == Some(b'/') && self.peek2() == Some(b'*') {
                self.pos += 2;
                depth += 1;
            } else if self.peek() == Some(b'*') && self.peek2() == Some(b'/') {
                self.pos += 2;
                depth -= 1;
            } else {
                self.advance();
            }
        }
        if depth != 0 {
            return Err(format!("Unterminated KDL block comment at line {}", self.line));
        }
        Ok(())
    }

    fn skip_inline_ws(&mut self) -> Result<(), String> {
        loop {
            while let Some(b) = self.peek() {
                if b == b' ' || b == b'\t' {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            if self.peek() == Some(b'/') && self.peek2() == Some(b'*') {
                self.skip_block_comment()?;
                continue;
            }
            if self.peek() == Some(b'\\') {
                // Line continuation
                let saved = self.pos;
                let saved_line = self.line;
                self.pos += 1;
                while let Some(b) = self.peek() {
                    if b == b' ' || b == b'\t' {
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
                if self.peek() == Some(b'/') && self.peek2() == Some(b'/') {
                    while let Some(b) = self.peek() {
                        if b == b'\n' || b == b'\r' {
                            break;
                        }
                        self.pos += 1;
                    }
                }
                if self.peek() == Some(b'\r') {
                    self.pos += 1;
                }
                if self.peek() == Some(b'\n') {
                    self.advance();
                    continue;
                }
                self.pos = saved;
                self.line = saved_line;
            }
            break;
        }
        Ok(())
    }

    fn skip_ws_and_newlines(&mut self) -> Result<(), String> {
        loop {
            match self.peek() {
                Some(b' ' | b'\t' | b'\r' | b'\n' | b';') => {
                    self.advance();
                }
                Some(b'/') if self.peek2() == Some(b'/') => {
                    while let Some(b) = self.peek() {
                        if b == b'\n' {
                            break;
                        }
                        self.pos += 1;
                    }
                }
                Some(b'/') if self.peek2() == Some(b'*') => {
                    self.skip_block_comment()?;
                }
                _ => break,
            }
        }
        Ok(())
    }

    fn parse_document(&mut self) -> Result<KdlDocument, String> {
        let mut nodes = Vec::new();
        loop {
            self.skip_ws_and_newlines()?;
            if self.pos >= self.bytes.len() {
                break;
            }
            if self.peek() == Some(b'/') && self.peek2() == Some(b'-') {
                self.pos += 2;
                self.skip_ws_and_newlines()?;
                let _ = self.parse_node()?;
                continue;
            }
            nodes.push(self.parse_node()?);
        }
        Ok(KdlDocument { nodes })
    }

    fn parse_children_block(&mut self) -> Result<Vec<KdlNode>, String> {
        // expects '{'
        self.pos += 1;
        let mut nodes = Vec::new();
        loop {
            self.skip_ws_and_newlines()?;
            match self.peek() {
                None => return Err(format!("Unterminated KDL children block at line {}", self.line)),
                Some(b'}') => {
                    self.pos += 1;
                    break;
                }
                Some(b'/') if self.peek2() == Some(b'-') => {
                    self.pos += 2;
                    self.skip_ws_and_newlines()?;
                    let _ = self.parse_node()?;
                }
                _ => nodes.push(self.parse_node()?),
            }
        }
        Ok(nodes)
    }

    fn skip_optional_type_annotation(&mut self) -> Result<(), String> {
        if self.peek() == Some(b'(') {
            self.pos += 1;
            self.skip_inline_ws()?;
            let _ = self.parse_string_or_ident()?;
            self.skip_inline_ws()?;
            if self.peek() != Some(b')') {
                return Err(format!("Expected ')' in KDL type annotation at line {}", self.line));
            }
            self.pos += 1;
            self.skip_inline_ws()?;
        }
        Ok(())
    }

    fn parse_node(&mut self) -> Result<KdlNode, String> {
        self.skip_optional_type_annotation()?;
        let name = self.parse_string_or_ident()?;
        let mut node = KdlNode::new(name);

        loop {
            self.skip_inline_ws()?;
            match self.peek() {
                None | Some(b'\n' | b'\r' | b';') => {
                    if matches!(self.peek(), Some(b'\n' | b'\r' | b';')) {
                        self.advance();
                    }
                    break;
                }
                Some(b'}') => {
                    break;
                }
                Some(b'/') if self.peek2() == Some(b'/') => {
                    while let Some(b) = self.peek() {
                        if b == b'\n' {
                            break;
                        }
                        self.pos += 1;
                    }
                    break;
                }
                Some(b'/') if self.peek2() == Some(b'-') => {
                    self.pos += 2;
                    self.skip_inline_ws()?;
                    if self.peek() == Some(b'{') {
                        let _ = self.parse_children_block()?;
                    } else {
                        let _ = self.parse_entry_or_prop()?;
                    }
                }
                Some(b'{') => {
                    node.children = self.parse_children_block()?;
                    self.skip_inline_ws()?;
                    if self.peek() == Some(b';') {
                        self.pos += 1;
                    }
                    break;
                }
                _ => match self.parse_entry_or_prop()? {
                    Entry::Arg(v) => node.args.push(v),
                    Entry::Prop(k, v) => node.props.push((k, v)),
                },
            }
        }
        Ok(node)
    }

    fn parse_entry_or_prop(&mut self) -> Result<Entry, String> {
        let saved_pos = self.pos;
        let saved_line = self.line;

        // Try property `key=value` if not starting with '(' or '#'
        if !matches!(self.peek(), Some(b'(' | b'#')) {
            if let Ok(key) = self.parse_string_or_ident() {
                if self.peek() == Some(b'=') {
                    self.pos += 1;
                    self.skip_optional_type_annotation()?;
                    let val = self.parse_value()?;
                    return Ok(Entry::Prop(key, val));
                }
            }
        }

        // Rewind and parse positional argument
        self.pos = saved_pos;
        self.line = saved_line;
        self.skip_optional_type_annotation()?;
        let val = self.parse_value()?;
        Ok(Entry::Arg(val))
    }

    fn parse_value(&mut self) -> Result<KdlValue, String> {
        match self.peek() {
            Some(b'"') => Ok(KdlValue::String(self.parse_quoted_string()?)),
            Some(b'#') => self.parse_hash_token(),
            Some(b'r') if matches!(self.peek2(), Some(b'"' | b'#')) => {
                // Legacy KDL v1 raw string r#"..."#
                self.pos += 1;
                Ok(KdlValue::String(self.parse_raw_string()?))
            }
            Some(_) => {
                let raw = self.parse_bare_token()?;
                Ok(parse_scalar_token(&raw))
            }
            None => Err(format!("Unexpected EOF while parsing KDL value at line {}", self.line)),
        }
    }

    fn parse_hash_token(&mut self) -> Result<KdlValue, String> {
        // Either KDL 2.0 raw string #"..."# / ##"..."## or keyword #true/#false/#null/#inf/#-inf/#nan
        let start = self.pos;
        let mut hashes = 0usize;
        while self.peek() == Some(b'#') {
            self.pos += 1;
            hashes += 1;
        }
        if self.peek() == Some(b'"') {
            self.pos = start;
            return Ok(KdlValue::String(self.parse_raw_string()?));
        }
        if hashes == 1 {
            let kw = self.parse_bare_token()?;
            return match kw.as_str() {
                "true" => Ok(KdlValue::Bool(true)),
                "false" => Ok(KdlValue::Bool(false)),
                "null" => Ok(KdlValue::Null),
                "inf" => Ok(KdlValue::Float(f64::INFINITY)),
                "-inf" => Ok(KdlValue::Float(f64::NEG_INFINITY)),
                "nan" => Ok(KdlValue::Float(f64::NAN)),
                other => Err(format!(
                    "Unknown KDL keyword '#{}' at line {}",
                    other, self.line
                )),
            };
        }
        Err(format!("Invalid '#' token in KDL at line {}", self.line))
    }

    fn parse_raw_string(&mut self) -> Result<String, String> {
        let mut hashes = 0usize;
        while self.peek() == Some(b'#') {
            self.pos += 1;
            hashes += 1;
        }
        if self.peek() != Some(b'"') {
            return Err(format!("Expected '\"' in raw KDL string at line {}", self.line));
        }
        // Check triple-quoted raw multiline string
        let triple = self.bytes.get(self.pos..self.pos + 3) == Some(b"\"\"\"");
        if triple {
            self.pos += 3;
        } else {
            self.pos += 1;
        }
        let start = self.pos;
        while self.pos < self.bytes.len() {
            let matched_quotes = if triple {
                self.bytes.get(self.pos..self.pos + 3) == Some(b"\"\"\"")
            } else {
                self.peek() == Some(b'"')
            };
            if matched_quotes {
                let quote_len = if triple { 3 } else { 1 };
                let after_quotes = self.pos + quote_len;
                let mut ok = true;
                for i in 0..hashes {
                    if self.bytes.get(after_quotes + i) != Some(&b'#') {
                        ok = false;
                        break;
                    }
                }
                if ok {
                    let s = self.src[start..self.pos].to_string();
                    self.pos = after_quotes + hashes;
                    return Ok(s);
                }
            }
            self.advance();
        }
        Err(format!("Unterminated KDL raw string at line {}", self.line))
    }

    fn parse_quoted_string(&mut self) -> Result<String, String> {
        if self.bytes.get(self.pos..self.pos + 3) == Some(b"\"\"\"") {
            self.pos += 3;
            let mut out = String::new();
            while self.pos < self.bytes.len() {
                if self.bytes.get(self.pos..self.pos + 3) == Some(b"\"\"\"") {
                    self.pos += 3;
                    return Ok(out);
                }
                if self.peek() == Some(b'\\') {
                    self.pos += 1;
                    self.parse_escape(&mut out)?;
                } else {
                    let ch = self.src[self.pos..].chars().next().unwrap();
                    self.pos += ch.len_utf8();
                    if ch == '\n' {
                        self.line += 1;
                    }
                    out.push(ch);
                }
            }
            return Err(format!("Unterminated multiline KDL string at line {}", self.line));
        }

        self.pos += 1; // skip opening '"'
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            match self.peek() {
                Some(b'"') => {
                    self.pos += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.pos += 1;
                    self.parse_escape(&mut out)?;
                }
                _ => {
                    let ch = self.src[self.pos..].chars().next().unwrap();
                    self.pos += ch.len_utf8();
                    if ch == '\n' {
                        self.line += 1;
                    }
                    out.push(ch);
                }
            }
        }
        Err(format!("Unterminated KDL string at line {}", self.line))
    }

    fn parse_escape(&mut self, out: &mut String) -> Result<(), String> {
        match self.advance() {
            Some(b'n') => out.push('\n'),
            Some(b'r') => out.push('\r'),
            Some(b't') => out.push('\t'),
            Some(b'\\') => out.push('\\'),
            Some(b'"') => out.push('"'),
            Some(b'/') => out.push('/'),
            Some(b'b') => out.push('\u{0008}'),
            Some(b'f') => out.push('\u{000C}'),
            Some(b's') => out.push(' '),
            Some(b'u') => {
                if self.advance() != Some(b'{') {
                    return Err(format!("Expected '{{' in \\u escape at line {}", self.line));
                }
                let start = self.pos;
                while let Some(b) = self.peek() {
                    if b == b'}' {
                        break;
                    }
                    self.pos += 1;
                }
                let hex = &self.src[start..self.pos];
                if self.advance() != Some(b'}') {
                    return Err(format!("Expected '}}' in \\u escape at line {}", self.line));
                }
                let code = u32::from_str_radix(hex, 16)
                    .map_err(|_| format!("Invalid unicode escape '\\u{{{}}}' at line {}", hex, self.line))?;
                let ch = char::from_u32(code)
                    .ok_or_else(|| format!("Invalid unicode scalar U+{:X} at line {}", code, self.line))?;
                out.push(ch);
            }
            Some(other) => out.push(other as char),
            None => return Err(format!("Unexpected EOF in KDL string escape at line {}", self.line)),
        }
        Ok(())
    }

    fn parse_string_or_ident(&mut self) -> Result<String, String> {
        match self.peek() {
            Some(b'"') => self.parse_quoted_string(),
            Some(b'#') => self.parse_raw_string(),
            Some(b'r') if matches!(self.peek2(), Some(b'"' | b'#')) => {
                self.pos += 1;
                self.parse_raw_string()
            }
            _ => self.parse_bare_token(),
        }
    }

    fn parse_bare_token(&mut self) -> Result<String, String> {
        let start = self.pos;
        while let Some(b) = self.peek() {
            if is_bare_ident_char(b) {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            return Err(format!(
                "Unexpected character {:?} in KDL at line {}",
                self.peek().map(|b| b as char),
                self.line
            ));
        }
        Ok(self.src[start..self.pos].to_string())
    }
}

enum Entry {
    Arg(KdlValue),
    Prop(String, KdlValue),
}

fn parse_scalar_token(raw: &str) -> KdlValue {
    match raw {
        "true" => return KdlValue::Bool(true),
        "false" => return KdlValue::Bool(false),
        "null" => return KdlValue::Null,
        _ => {}
    }

    let cleaned_owned;
    let s = if raw.contains('_') {
        cleaned_owned = raw.replace('_', "");
        cleaned_owned.as_str()
    } else {
        raw
    };

    let (neg, body) = if let Some(rest) = s.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = s.strip_prefix('+') {
        (false, rest)
    } else {
        (false, s)
    };

    if let Some(hex) = body.strip_prefix("0x").or_else(|| body.strip_prefix("0X")) {
        if let Ok(v) = i64::from_str_radix(hex, 16) {
            return KdlValue::Int(if neg { -v } else { v });
        }
    } else if let Some(bin) = body.strip_prefix("0b").or_else(|| body.strip_prefix("0B")) {
        if let Ok(v) = i64::from_str_radix(bin, 2) {
            return KdlValue::Int(if neg { -v } else { v });
        }
    } else if let Some(oct) = body.strip_prefix("0o").or_else(|| body.strip_prefix("0O")) {
        if let Ok(v) = i64::from_str_radix(oct, 8) {
            return KdlValue::Int(if neg { -v } else { v });
        }
    } else if body.bytes().next().is_some_and(|b| b.is_ascii_digit()) {
        if let Ok(v) = s.parse::<i64>() {
            return KdlValue::Int(v);
        }
        if let Ok(f) = s.parse::<f64>() {
            return KdlValue::Float(f);
        }
    }

    KdlValue::String(raw.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_kdl_roundtrip_and_features() {
        let mut doc = KdlDocument::new();
        doc.push(
            KdlNode::new("manda-cache")
                .with_prop("version", KdlValue::Int(2))
                .with_prop("enabled", KdlValue::Bool(true))
                .with_child(
                    KdlNode::new("config")
                        .with_prop("output", KdlValue::String("dist/out.dex".into()))
                        .with_prop("contracts", KdlValue::String("enforce".into()))
                        .with_prop("allow-unused", KdlValue::Bool(false)),
                )
                .with_child(
                    KdlNode::new("input")
                        .with_str_arg("src/main.manda")
                        .with_prop("hash", KdlValue::String("0123456789abcdef".into()))
                        .with_prop("size", KdlValue::Int(4096)),
                ),
        );

        let text = doc.to_kdl_string();
        let parsed = KdlDocument::parse(&text).expect("KDL roundtrip parse failed");
        assert_eq!(parsed, doc);

        let root = parsed.first("manda-cache").unwrap();
        assert_eq!(root.prop_i64("version"), Some(2));
        assert_eq!(root.prop_bool("enabled"), Some(true));
        let input = root.children_named("input").next().unwrap();
        assert_eq!(input.arg_str(0), Some("src/main.manda"));
        assert_eq!(input.prop_str("hash"), Some("0123456789abcdef"));
    }

    #[test]
    fn test_kdl_comments_raw_strings_and_slashdash() {
        let src = r##"
        // line comment
        /* nested /* block */ comment */
        /- ignored-node "skip" { child 1 }
        manifest "demo" /- skipped=123 raw=#"a\b"c"# {
            stub "stubs/app.kdl" optional=#false
            count 0x2a
            ratio 3.5
            nothing #null
        }
        "##;
        let doc = KdlDocument::parse(src).expect("parse failed");
        assert_eq!(doc.nodes.len(), 1);
        let m = &doc.nodes[0];
        assert_eq!(m.name, "manifest");
        assert_eq!(m.arg_str(0), Some("demo"));
        assert_eq!(m.prop_str("raw"), Some(r#"a\b"c"#));
        assert_eq!(m.children.len(), 4);
        assert_eq!(m.children[0].arg_str(0), Some("stubs/app.kdl"));
        assert_eq!(m.children[0].prop_bool("optional"), Some(false));
        assert_eq!(m.children[1].arg(0), Some(&KdlValue::Int(42)));
        assert_eq!(m.children[2].arg(0), Some(&KdlValue::Float(3.5)));
        assert_eq!(m.children[3].arg(0), Some(&KdlValue::Null));
    }

    #[test]
    fn test_spec_grammar_kdl_parses_cleanly() {
        let path = std::path::Path::new("spec/grammar.kdl");
        if path.exists() {
            let text = std::fs::read_to_string(path).expect("read spec/grammar.kdl");
            let doc = KdlDocument::parse(&text).expect("spec/grammar.kdl must be valid KDL 2.0");
            let grammar = doc.first("grammar").expect("root grammar node");
            assert_eq!(grammar.arg_str(0), Some("manda"));
            let rules = grammar.children_named("rules").next().expect("rules block");
            assert!(rules.children.len() > 20, "expected grammar rules");
        }
    }

    #[test]
    fn test_spec_packages_and_cli_kdl_parse_cleanly() {
        let pkg_path = std::path::Path::new("spec/packages.kdl");
        if pkg_path.exists() {
            let text = std::fs::read_to_string(pkg_path).expect("read spec/packages.kdl");
            let doc = KdlDocument::parse(&text).expect("spec/packages.kdl must be valid KDL 2.0");
            let root = doc.first("meta").expect("root meta node");
            assert_eq!(root.prop_str("lockfile"), Some("manda.lock.kdl"));
        }
        let cli_path = std::path::Path::new("spec/cli.kdl");
        if cli_path.exists() {
            let text = std::fs::read_to_string(cli_path).expect("read spec/cli.kdl");
            let doc = KdlDocument::parse(&text).expect("spec/cli.kdl must be valid KDL 2.0");
            let cli = doc.first("cli").expect("root cli node");
            assert_eq!(cli.prop_str("binary"), Some("manda"));
        }
    }
}
