//! Obsidian Bases (`.base` files): views over the vault's notes, filtered,
//! sorted and grouped by their properties. View only: Jotdown shows the
//! table, card and list views; properties are edited in the notes.
//!
//! Supported: `filters` (`and` / `or` / `not` and expressions such as
//! `file.hasTag("x")`, `file.inFolder("x")`, `file.folder != "x"`,
//! `note.year >= 2020`, `note.genres.contains("Drama")`, `&&`, `||`, `!`),
//! `properties.<p>.displayName`, and per view: `type` (table, cards, list),
//! `name`, `filters`, `order`, `sort`, `groupBy`, `limit`, `image` and
//! `summaries`. Formulas aren't evaluated (their columns stay empty, with
//! a warning).

use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------- YAML ----

/// The YAML subset `.base` files use: block maps and lists, flow lists,
/// quoted and plain scalars, `#` comment lines.
#[derive(Clone, Debug, PartialEq)]
pub enum Yaml {
    Null,
    Str(String),
    List(Vec<Yaml>),
    Map(Vec<(String, Yaml)>),
}

impl Yaml {
    pub fn get(&self, key: &str) -> Option<&Yaml> {
        match self {
            Yaml::Map(m) => m.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    pub fn str(&self) -> Option<&str> {
        match self {
            Yaml::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn list(&self) -> &[Yaml] {
        match self {
            Yaml::List(l) => l,
            _ => &[],
        }
    }
}

fn unquote(s: &str) -> String {
    let s = s.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        let mut out = String::new();
        let mut chars = s[1..s.len() - 1].chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' => match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some(c) => out.push(c),
                    None => {}
                },
                c => out.push(c),
            }
        }
        return out;
    }
    if s.len() >= 2 && s.starts_with('\'') && s.ends_with('\'') {
        return s[1..s.len() - 1].replace("''", "'");
    }
    s.to_string()
}

fn scalar(s: &str) -> Yaml {
    let s = s.trim();
    if let Some(inner) = s.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
        return Yaml::List(
            split_top(inner, ',')
                .into_iter()
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .map(|x| scalar(&x))
                .collect(),
        );
    }
    if s.is_empty() || s == "~" || s == "null" {
        return Yaml::Null;
    }
    Yaml::Str(unquote(s))
}

/// Split `s` at `sep` outside quotes and brackets.
fn split_top(s: &str, sep: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let (mut depth, mut quote) = (0i32, None::<char>);
    for c in s.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '[' | '(' | '{') => depth += 1,
            (None, ']' | ')' | '}') => depth -= 1,
            (None, c) if c == sep && depth == 0 => {
                out.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    out.push(cur);
    out
}

/// `key: value` at the start of `s` (key plain or quoted, no brackets).
fn map_entry(s: &str) -> Option<(String, &str)> {
    let (key, rest) = if let Some(q) = s.strip_prefix('"') {
        let end = q.find('"')?;
        (q[..end].to_string(), q[end + 1..].strip_prefix(':')?)
    } else {
        let at = s.find(':')?;
        let key = &s[..at];
        if key.is_empty() || key.contains(['(', '"', '\'', '[', '!', '=', '<', '>', '&', '|']) {
            return None;
        }
        (key.trim().to_string(), &s[at + 1..])
    };
    (rest.is_empty() || rest.starts_with(' ')).then_some((key, rest.trim()))
}

pub fn parse_yaml(text: &str) -> Yaml {
    let mut lines: Vec<(usize, String)> = text
        .lines()
        .map(|l| l.trim_end())
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
        .map(|l| (l.len() - l.trim_start().len(), l.trim_start().to_string()))
        .collect();
    let mut i = 0;
    let ind = lines.first().map_or(0, |l| l.0);
    block(&mut lines, &mut i, ind)
}

fn block(lines: &mut [(usize, String)], i: &mut usize, ind: usize) -> Yaml {
    let Some((first_ind, first)) = lines.get(*i).cloned() else { return Yaml::Null };
    if first_ind < ind {
        return Yaml::Null;
    }
    let ind = first_ind;
    if first == "-" || first.starts_with("- ") {
        let mut items = Vec::new();
        while let Some((li, l)) = lines.get(*i).cloned() {
            if li != ind || !(l == "-" || l.starts_with("- ")) {
                break;
            }
            let rest = l[1..].trim_start().to_string();
            if rest.is_empty() {
                *i += 1;
                items.push(block(lines, i, ind + 1));
            } else if map_entry(&rest).is_some() {
                // `- key: value`: a map starting on this line.
                let col = ind + (l.len() - rest.len());
                lines[*i] = (col, rest);
                items.push(block(lines, i, col));
            } else {
                *i += 1;
                items.push(scalar(&rest));
            }
        }
        return Yaml::List(items);
    }
    let mut map = Vec::new();
    while let Some((li, l)) = lines.get(*i).cloned() {
        if li != ind {
            break;
        }
        let Some((key, rest)) = map_entry(&l) else {
            *i += 1;
            continue;
        };
        *i += 1;
        let value = if rest.is_empty() {
            match lines.get(*i) {
                Some((ni, nl)) if *ni > ind || (*ni == ind && nl.starts_with('-')) => block(lines, i, *ni),
                _ => Yaml::Null,
            }
        } else {
            scalar(rest)
        };
        map.push((key, value));
    }
    Yaml::Map(map)
}

// -------------------------------------------------------------- values ----

/// A property value.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Null,
    Str(String),
    Num(f64),
    Bool(bool),
    List(Vec<Val>),
}

impl Val {
    fn from_text(t: &str) -> Val {
        let t = t.trim();
        match t {
            "" => Val::Null,
            "true" => Val::Bool(true),
            "false" => Val::Bool(false),
            _ => t.parse::<f64>().map(Val::Num).unwrap_or_else(|_| Val::Str(t.to_string())),
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            Val::Null => true,
            Val::Str(s) => s.is_empty(),
            Val::List(l) => l.is_empty(),
            _ => false,
        }
    }

    fn truthy(&self) -> bool {
        match self {
            Val::Bool(b) => *b,
            Val::Num(n) => *n != 0.0,
            v => !v.is_empty(),
        }
    }

    /// As shown in a cell.
    pub fn display(&self) -> String {
        match self {
            Val::Null => String::new(),
            Val::Str(s) => s.clone(),
            Val::Num(n) if n.fract() == 0.0 && n.abs() < 1e15 => format!("{}", *n as i64),
            Val::Num(n) => format!("{n:.2}"),
            Val::Bool(true) => "Yes".into(),
            Val::Bool(false) => "No".into(),
            Val::List(l) => l.iter().map(Val::display).collect::<Vec<_>>().join(", "),
        }
    }

    fn num(&self) -> Option<f64> {
        match self {
            Val::Num(n) => Some(*n),
            Val::Str(s) => s.parse().ok(),
            Val::Bool(b) => Some(f64::from(*b as u8)),
            _ => None,
        }
    }
}

/// Order for sorting: empty values last, numbers by value, else text
/// (ignoring case; ISO dates sort correctly as text).
fn cmp_val(a: &Val, b: &Val) -> Ordering {
    match (a.is_empty(), b.is_empty()) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        _ => {}
    }
    if let (Val::Num(x), Val::Num(y)) = (a, b) {
        return x.partial_cmp(y).unwrap_or(Ordering::Equal);
    }
    a.display().to_lowercase().cmp(&b.display().to_lowercase())
}

fn eq_val(a: &Val, b: &Val) -> bool {
    match (a, b) {
        (Val::Num(x), y) | (y, Val::Num(x)) => y.num() == Some(*x),
        (Val::Bool(x), Val::Bool(y)) => x == y,
        (Val::List(l), v) | (v, Val::List(l)) if !matches!(v, Val::List(_)) => l.iter().any(|x| eq_val(x, v)),
        _ => a.display() == b.display(),
    }
}

// ---------------------------------------------------------------- rows ----

/// One note, as Bases sees it.
#[derive(Clone, Debug)]
pub struct Row {
    pub path: PathBuf,
    /// Path relative to the vault, with `/`.
    pub rel: String,
    pub props: HashMap<String, Val>,
    /// Frontmatter keys, in the order written.
    pub keys: Vec<String>,
    /// Tags (frontmatter and inline), lower-case, no `#`.
    pub tags: Vec<String>,
    pub mtime: String,
    pub ctime: String,
    pub size: u64,
}

fn time_string(t: std::io::Result<std::time::SystemTime>) -> String {
    let Ok(secs) = t.and_then(|t| {
        t.duration_since(std::time::UNIX_EPOCH)
            .map_err(std::io::Error::other)
    }) else {
        return String::new();
    };
    // Days since the epoch to a civil date (UTC).
    let s = secs.as_secs() as i64;
    let (days, rem) = (s.div_euclid(86_400), s.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", rem / 3600, rem % 3600 / 60)
}

/// Every note in `vault` with its properties (reads each note).
pub fn load_rows(vault: &Path) -> Vec<Row> {
    crate::vault::all_notes(vault)
        .into_iter()
        .filter_map(|p| {
            let text = std::fs::read_to_string(&p).ok()?;
            let meta = std::fs::metadata(&p).ok();
            let mut props = HashMap::new();
            let mut keys = Vec::new();
            if let Some(fm) = crate::frontmatter::parse(&text) {
                for prop in fm.props {
                    let v = match prop.value {
                        crate::frontmatter::Value::Empty => Val::Null,
                        crate::frontmatter::Value::Text(t) => Val::from_text(&t),
                        crate::frontmatter::Value::List { items, .. } => {
                            Val::List(items.iter().map(|i| Val::from_text(&i.text)).collect())
                        }
                    };
                    keys.push(prop.key.clone());
                    props.insert(prop.key, v);
                }
            }
            let rel = p
                .strip_prefix(vault)
                .unwrap_or(&p)
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            Some(Row {
                tags: crate::search::note_tags(&text),
                mtime: time_string(meta.as_ref().map_or(Err(std::io::Error::other("")), |m| m.modified())),
                ctime: time_string(meta.as_ref().map_or(Err(std::io::Error::other("")), |m| m.created())),
                size: meta.map_or(0, |m| m.len()),
                rel,
                path: p,
                props,
                keys,
            })
        })
        .collect()
}

impl Row {
    fn folder(&self) -> &str {
        self.rel.rsplit_once('/').map_or("", |(f, _)| f)
    }

    /// The value of a property: `file.name`, `note.x` (or just `x`),
    /// `formula.x` (not evaluated: empty).
    pub fn get(&self, prop: &str) -> Val {
        let name = self.rel.rsplit('/').next().unwrap_or("");
        let stem = name.strip_suffix(".md").unwrap_or(name);
        match prop {
            "file.name" => Val::Str(name.to_string()),
            "file.basename" => Val::Str(stem.to_string()),
            "file.path" => Val::Str(self.rel.clone()),
            "file.folder" => Val::Str(self.folder().to_string()),
            "file.ext" => Val::Str(name.rsplit_once('.').map_or("", |(_, e)| e).to_string()),
            "file.mtime" => Val::Str(self.mtime.clone()),
            "file.ctime" => Val::Str(self.ctime.clone()),
            "file.size" => Val::Num(self.size as f64),
            "file.tags" => Val::List(self.tags.iter().cloned().map(Val::Str).collect()),
            _ if prop.starts_with("formula.") => Val::Null,
            _ => {
                let key = prop.strip_prefix("note.").unwrap_or(prop);
                self.props
                    .get(key)
                    .or_else(|| self.props.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v))
                    .cloned()
                    .unwrap_or(Val::Null)
            }
        }
    }

    fn has_tag(&self, want: &str) -> bool {
        let want = want.trim_start_matches('#').to_lowercase();
        self.tags.iter().any(|t| *t == want || t.strip_prefix(&want).is_some_and(|r| r.starts_with('/')))
    }
}

// --------------------------------------------------------- expressions ----

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Ident(String),
    Str(String),
    Num(f64),
    Op(&'static str),
}

fn lex(s: &str) -> Result<Vec<Tok>, String> {
    let mut out = Vec::new();
    let c: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
        } else if ch == '"' || ch == '\'' {
            let mut j = i + 1;
            let mut v = String::new();
            while j < c.len() && c[j] != ch {
                if c[j] == '\\' && j + 1 < c.len() {
                    j += 1;
                }
                v.push(c[j]);
                j += 1;
            }
            out.push(Tok::Str(v));
            i = j + 1;
        } else if ch.is_ascii_digit() {
            let mut j = i;
            while j < c.len() && (c[j].is_ascii_digit() || c[j] == '.') {
                j += 1;
            }
            let t: String = c[i..j].iter().collect();
            out.push(Tok::Num(t.parse().map_err(|_| format!("bad number {t}"))?));
            i = j;
        } else if ch.is_alphabetic() || ch == '_' {
            let mut j = i;
            while j < c.len() && (c[j].is_alphanumeric() || matches!(c[j], '_' | '.' | '-')) {
                j += 1;
            }
            out.push(Tok::Ident(c[i..j].iter().collect()));
            i = j;
        } else {
            let two: String = c[i..(i + 2).min(c.len())].iter().collect();
            let op = ["==", "!=", ">=", "<=", "&&", "||"].into_iter().find(|o| *o == two);
            if let Some(op) = op {
                out.push(Tok::Op(op));
                i += 2;
            } else {
                let op = ["(", ")", ",", "!", ">", "<"]
                    .into_iter()
                    .find(|o| o.starts_with(ch))
                    .ok_or_else(|| format!("unexpected “{ch}”"))?;
                out.push(Tok::Op(op));
                i += 1;
            }
        }
    }
    Ok(out)
}

#[derive(Clone, Debug)]
enum Expr {
    Lit(Val),
    Prop(String),
    Call(String, Vec<Expr>),
    Not(Box<Expr>),
    Bin(&'static str, Box<Expr>, Box<Expr>),
}

struct Parser {
    toks: Vec<Tok>,
    at: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.at)
    }
    fn eat(&mut self, op: &str) -> bool {
        if self.peek() == Some(&Tok::Op(match op {
            "(" => "(",
            ")" => ")",
            "," => ",",
            "!" => "!",
            "&&" => "&&",
            "||" => "||",
            _ => return false,
        })) {
            self.at += 1;
            return true;
        }
        false
    }
    fn or(&mut self) -> Result<Expr, String> {
        let mut e = self.and()?;
        while self.eat("||") {
            e = Expr::Bin("||", Box::new(e), Box::new(self.and()?));
        }
        Ok(e)
    }
    fn and(&mut self) -> Result<Expr, String> {
        let mut e = self.unary()?;
        while self.eat("&&") {
            e = Expr::Bin("&&", Box::new(e), Box::new(self.unary()?));
        }
        Ok(e)
    }
    fn unary(&mut self) -> Result<Expr, String> {
        if self.eat("!") {
            return Ok(Expr::Not(Box::new(self.unary()?)));
        }
        let left = self.primary()?;
        if let Some(Tok::Op(op @ ("==" | "!=" | ">" | "<" | ">=" | "<="))) = self.peek().cloned() {
            self.at += 1;
            let right = self.primary()?;
            return Ok(Expr::Bin(op, Box::new(left), Box::new(right)));
        }
        Ok(left)
    }
    fn primary(&mut self) -> Result<Expr, String> {
        let tok = self.peek().cloned().ok_or("expression ends early")?;
        self.at += 1;
        match tok {
            Tok::Str(s) => Ok(Expr::Lit(Val::Str(s))),
            Tok::Num(n) => Ok(Expr::Lit(Val::Num(n))),
            Tok::Op("(") => {
                let e = self.or()?;
                if !self.eat(")") {
                    return Err("missing “)”".into());
                }
                Ok(e)
            }
            Tok::Ident(id) => {
                match id.as_str() {
                    "true" => return Ok(Expr::Lit(Val::Bool(true))),
                    "false" => return Ok(Expr::Lit(Val::Bool(false))),
                    "null" => return Ok(Expr::Lit(Val::Null)),
                    _ => {}
                }
                if self.eat("(") {
                    let mut args = Vec::new();
                    if !self.eat(")") {
                        loop {
                            args.push(self.or()?);
                            if self.eat(")") {
                                break;
                            }
                            if !self.eat(",") {
                                return Err("expected “,” or “)”".into());
                            }
                        }
                    }
                    return Ok(Expr::Call(id, args));
                }
                Ok(Expr::Prop(id))
            }
            Tok::Op(o) => Err(format!("unexpected “{o}”")),
        }
    }
}

fn parse_expr(s: &str) -> Result<Expr, String> {
    let mut p = Parser { toks: lex(s)?, at: 0 };
    let e = p.or()?;
    if p.at != p.toks.len() {
        return Err("unexpected text after the expression".into());
    }
    Ok(e)
}

fn eval(e: &Expr, row: &Row) -> Result<Val, String> {
    Ok(match e {
        Expr::Lit(v) => v.clone(),
        Expr::Prop(p) => row.get(p),
        Expr::Not(x) => Val::Bool(!eval(x, row)?.truthy()),
        Expr::Bin("&&", a, b) => Val::Bool(eval(a, row)?.truthy() && eval(b, row)?.truthy()),
        Expr::Bin("||", a, b) => Val::Bool(eval(a, row)?.truthy() || eval(b, row)?.truthy()),
        Expr::Bin(op, a, b) => {
            let (x, y) = (eval(a, row)?, eval(b, row)?);
            Val::Bool(match *op {
                "==" => eq_val(&x, &y),
                "!=" => !eq_val(&x, &y),
                _ if x.is_empty() || y.is_empty() => false,
                ">" => cmp_val(&x, &y) == Ordering::Greater,
                "<" => cmp_val(&x, &y) == Ordering::Less,
                ">=" => cmp_val(&x, &y) != Ordering::Less,
                _ => cmp_val(&x, &y) != Ordering::Greater,
            })
        }
        Expr::Call(name, args) => {
            let vals = args.iter().map(|a| eval(a, row)).collect::<Result<Vec<_>, _>>()?;
            let text = |i: usize| vals.get(i).map(Val::display).unwrap_or_default();
            match name.as_str() {
                "file.hasTag" => Val::Bool(vals.iter().any(|v| row.has_tag(&v.display()))),
                "file.inFolder" => {
                    let f = text(0).trim_matches('/').to_string();
                    Val::Bool(row.folder() == f || row.folder().starts_with(&format!("{f}/")))
                }
                "file.hasProperty" => Val::Bool(!row.get(&format!("note.{}", text(0))).is_empty()),
                "file.hasLink" => Val::Bool(false),
                _ => {
                    // Methods on a property: `note.genres.contains("x")`.
                    let (prop, method) = name.rsplit_once('.').ok_or_else(|| format!("“{name}” isn't supported"))?;
                    let v = row.get(prop);
                    let arg = text(0).to_lowercase();
                    match method {
                        "contains" => Val::Bool(match &v {
                            Val::List(l) => l.iter().any(|x| x.display().to_lowercase() == arg),
                            v => v.display().to_lowercase().contains(&arg),
                        }),
                        "containsAny" => Val::Bool(vals.iter().any(|a| {
                            let a = a.display().to_lowercase();
                            match &v {
                                Val::List(l) => l.iter().any(|x| x.display().to_lowercase() == a),
                                v => v.display().to_lowercase().contains(&a),
                            }
                        })),
                        "startsWith" => Val::Bool(v.display().to_lowercase().starts_with(&arg)),
                        "endsWith" => Val::Bool(v.display().to_lowercase().ends_with(&arg)),
                        "isEmpty" => Val::Bool(v.is_empty()),
                        _ => return Err(format!("“{name}” isn't supported")),
                    }
                }
            }
        }
    })
}

// --------------------------------------------------------------- model ----

#[derive(Clone, Debug)]
enum Filter {
    All(Vec<Filter>),
    Any(Vec<Filter>),
    None(Vec<Filter>),
    Expr(Expr),
}

fn filter_from(y: &Yaml, warnings: &mut Vec<String>) -> Option<Filter> {
    match y {
        Yaml::Str(s) => match parse_expr(s) {
            Ok(e) => Some(Filter::Expr(e)),
            Err(e) => {
                warnings.push(format!("Filter “{s}” was skipped: {e}"));
                None
            }
        },
        Yaml::Map(_) => {
            let list = |k: &str, w: &mut Vec<String>| -> Option<Vec<Filter>> {
                y.get(k).map(|v| v.list().iter().filter_map(|f| filter_from(f, w)).collect())
            };
            if let Some(f) = list("and", warnings) {
                Some(Filter::All(f))
            } else if let Some(f) = list("or", warnings) {
                Some(Filter::Any(f))
            } else {
                list("not", warnings).map(Filter::None)
            }
        }
        _ => None,
    }
}

fn passes(f: &Filter, row: &Row) -> bool {
    match f {
        Filter::All(l) => l.iter().all(|f| passes(f, row)),
        Filter::Any(l) => l.is_empty() || l.iter().any(|f| passes(f, row)),
        Filter::None(l) => !l.iter().any(|f| passes(f, row)),
        // An expression that fails on a note (bad types) doesn't match.
        Filter::Expr(e) => eval(e, row).is_ok_and(|v| v.truthy()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Table,
    Cards,
    List,
}

#[derive(Clone, Debug)]
pub struct View {
    pub kind: Kind,
    pub name: String,
    filter: Option<Filter>,
    /// Properties shown, in order (`note.x` / `file.x` / `formula.x`).
    pub order: Vec<String>,
    sort: Vec<(String, bool)>,
    group_by: Option<(String, bool)>,
    limit: Option<usize>,
    /// Card image property.
    pub image: Option<String>,
    summaries: Vec<(String, String)>,
}

#[derive(Clone, Debug)]
pub struct Base {
    filter: Option<Filter>,
    names: HashMap<String, String>,
    pub views: Vec<View>,
    /// Parts of the file that were skipped.
    pub warnings: Vec<String>,
}

/// `title` → `note.title`; `file.x` / `note.x` / `formula.x` stay.
fn full_prop(p: &str) -> String {
    let p = p.trim();
    if p.starts_with("note.") || p.starts_with("file.") || p.starts_with("formula.") {
        p.to_string()
    } else {
        format!("note.{p}")
    }
}

pub fn parse(text: &str) -> Base {
    let y = parse_yaml(text);
    let mut warnings = Vec::new();
    let filter = y.get("filters").and_then(|f| filter_from(f, &mut warnings));
    let mut names = HashMap::new();
    if let Some(Yaml::Map(props)) = y.get("properties") {
        for (k, v) in props {
            if let Some(n) = v.get("displayName").and_then(Yaml::str) {
                names.insert(full_prop(k), n.to_string());
            }
        }
    }
    if y.get("formulas").is_some() {
        warnings.push("Formulas aren't supported yet; their columns are left empty".into());
    }
    let mut views = Vec::new();
    for v in y.get("views").map(Yaml::list).unwrap_or(&[]) {
        let kind = match v.get("type").and_then(Yaml::str).unwrap_or("table") {
            "cards" => Kind::Cards,
            "list" => Kind::List,
            "table" => Kind::Table,
            other => {
                warnings.push(format!("“{other}” views aren't supported; shown as a table"));
                Kind::Table
            }
        };
        // true = ascending.
        let dir = |m: &Yaml| !m.get("direction").and_then(Yaml::str).is_some_and(|d| d.eq_ignore_ascii_case("DESC"));
        let prop_of = |m: &Yaml| m.get("property").and_then(Yaml::str).map(full_prop);
        views.push(View {
            kind,
            name: v.get("name").and_then(Yaml::str).unwrap_or("View").to_string(),
            filter: v.get("filters").and_then(|f| filter_from(f, &mut warnings)),
            order: v.get("order").map(Yaml::list).unwrap_or(&[]).iter().filter_map(Yaml::str).map(full_prop).collect(),
            sort: v
                .get("sort")
                .map(Yaml::list)
                .unwrap_or(&[])
                .iter()
                .filter_map(|s| Some((prop_of(s)?, dir(s))))
                .collect(),
            group_by: v.get("groupBy").and_then(|g| Some((prop_of(g)?, dir(g)))),
            limit: v.get("limit").and_then(Yaml::str).and_then(|l| l.parse().ok()),
            image: v.get("image").and_then(Yaml::str).filter(|s| !s.is_empty()).map(full_prop),
            summaries: match v.get("summaries") {
                Some(Yaml::Map(m)) => m
                    .iter()
                    .filter_map(|(k, s)| Some((full_prop(k), s.str()?.to_string())))
                    .collect(),
                _ => Vec::new(),
            },
        });
    }
    if views.is_empty() {
        views.push(View {
            kind: Kind::Table,
            name: "Table".into(),
            filter: None,
            order: vec!["file.name".into()],
            sort: Vec::new(),
            group_by: None,
            limit: None,
            image: None,
            summaries: Vec::new(),
        });
    }
    Base { filter, names, views, warnings }
}

impl Base {
    /// A column's heading: its `displayName`, else a readable name.
    pub fn label(&self, prop: &str) -> String {
        if let Some(n) = self.names.get(prop) {
            return n.clone();
        }
        match prop {
            "file.name" | "file.basename" => "Name".into(),
            "file.folder" => "Folder".into(),
            "file.path" => "Path".into(),
            "file.mtime" => "Modified".into(),
            "file.ctime" => "Created".into(),
            "file.size" => "Size".into(),
            "file.tags" => "Tags".into(),
            "file.ext" => "Extension".into(),
            p => p.split_once('.').map_or(p, |(_, n)| n).to_string(),
        }
    }

    /// The rows of view `v`, filtered, sorted and grouped.
    pub fn evaluate(&self, v: usize, rows: &[Row]) -> Output {
        let Some(view) = self.views.get(v) else { return Output::default() };
        let mut hits: Vec<&Row> = rows
            .iter()
            .filter(|r| self.filter.as_ref().is_none_or(|f| passes(f, r)))
            .filter(|r| view.filter.as_ref().is_none_or(|f| passes(f, r)))
            .collect();
        hits.sort_by(|a, b| {
            if let Some((g, asc)) = &view.group_by {
                let o = cmp_val(&a.get(g), &b.get(g));
                let o = if *asc { o } else { o.reverse() };
                if o != Ordering::Equal {
                    return o;
                }
            }
            for (p, asc) in &view.sort {
                let (x, y) = (a.get(p), b.get(p));
                // Empty values stay last either way.
                let o = match (x.is_empty(), y.is_empty()) {
                    (false, false) if !*asc => cmp_val(&x, &y).reverse(),
                    _ => cmp_val(&x, &y),
                };
                if o != Ordering::Equal {
                    return o;
                }
            }
            a.rel.to_lowercase().cmp(&b.rel.to_lowercase())
        });
        if let Some(n) = view.limit {
            hits.truncate(n);
        }
        let columns: Vec<String> = if view.order.is_empty() { vec!["file.name".into()] } else { view.order.clone() };
        let mut groups: Vec<Group> = Vec::new();
        for r in &hits {
            let label = view.group_by.as_ref().map(|(g, _)| r.get(g).display());
            if groups.last().is_none_or(|g| g.label != label) {
                groups.push(Group { label, rows: Vec::new() });
            }
            let cells = columns.iter().map(|c| cell(r, c)).collect();
            let image = view.image.as_ref().map(|p| r.get(p).display()).filter(|s| !s.is_empty());
            if let Some(g) = groups.last_mut() {
                g.rows.push(OutRow { path: r.path.clone(), cells, image });
            }
        }
        let summaries = columns
            .iter()
            .map(|c| {
                let (_, how) = view.summaries.iter().find(|(p, _)| p == c)?;
                Some(format!("{how}: {}", summary(how, hits.iter().map(|r| r.get(c)).collect())))
            })
            .collect();
        Output {
            labels: columns.iter().map(|c| self.label(c)).collect(),
            columns,
            groups,
            summaries,
            count: hits.len(),
        }
    }
}

/// A cell's text (`file.name` without `.md`).
fn cell(r: &Row, prop: &str) -> String {
    match prop {
        "file.name" => r.get("file.basename").display(),
        p => r.get(p).display(),
    }
}

fn summary(how: &str, vals: Vec<Val>) -> String {
    let filled: Vec<&Val> = vals.iter().filter(|v| !v.is_empty()).collect();
    let nums: Vec<f64> = filled.iter().filter_map(|v| v.num()).collect();
    let fmt = |n: f64| Val::Num(n).display();
    let mut sorted = filled.clone();
    sorted.sort_by(|a, b| cmp_val(a, b));
    match how.to_ascii_lowercase().as_str() {
        "sum" => fmt(nums.iter().sum()),
        "average" | "avg" if !nums.is_empty() => fmt(nums.iter().sum::<f64>() / nums.len() as f64),
        "min" => nums.iter().copied().reduce(f64::min).map(fmt).unwrap_or_default(),
        "max" => nums.iter().copied().reduce(f64::max).map(fmt).unwrap_or_default(),
        "range" => match (nums.iter().copied().reduce(f64::min), nums.iter().copied().reduce(f64::max)) {
            (Some(a), Some(b)) => fmt(b - a),
            _ => String::new(),
        },
        "median" if !nums.is_empty() => {
            let mut n = nums.clone();
            n.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
            let m = n.len() / 2;
            fmt(if n.len().is_multiple_of(2) { (n[m - 1] + n[m]) / 2.0 } else { n[m] })
        }
        "earliest" => sorted.first().map(|v| v.display()).unwrap_or_default(),
        "latest" => sorted.last().map(|v| v.display()).unwrap_or_default(),
        "empty" => (vals.len() - filled.len()).to_string(),
        "filled" => filled.len().to_string(),
        "unique" => {
            let mut u: Vec<String> = filled.iter().map(|v| v.display()).collect();
            u.sort();
            u.dedup();
            u.len().to_string()
        }
        "checked" => vals.iter().filter(|v| **v == Val::Bool(true)).count().to_string(),
        "unchecked" => vals.iter().filter(|v| **v != Val::Bool(true)).count().to_string(),
        "count" => vals.len().to_string(),
        _ => String::new(),
    }
}

#[derive(Clone, Debug, Default)]
pub struct Output {
    /// Property per column, and its heading.
    pub columns: Vec<String>,
    pub labels: Vec<String>,
    pub groups: Vec<Group>,
    /// Per column: `"Average: 3"`, if the view asks for one.
    pub summaries: Vec<Option<String>>,
    /// Matching notes.
    pub count: usize,
}

#[derive(Clone, Debug)]
pub struct Group {
    /// The group-by value (`None` without grouping).
    pub label: Option<String>,
    pub rows: Vec<OutRow>,
}

#[derive(Clone, Debug)]
pub struct OutRow {
    pub path: PathBuf,
    pub cells: Vec<String>,
    /// The card image (as written: a vault path, `[[link]]` or URL).
    pub image: Option<String>,
}

// --------------------------------------------------------- table views ----

/// Frontmatter keys that never become columns.
const SKIP_FIELDS: [&str; 6] = ["tags", "tag", "aliases", "alias", "cssclasses", "cssclass"];

/// A table view made in Jotdown: the notes with one tag, chosen columns and
/// one sort. Stored as a plain `.base` file that Obsidian also opens; any
/// `.base` file of this shape can be edited in Jotdown.
#[derive(Clone, Debug, PartialEq)]
pub struct TableView {
    /// Without `#`, lower-case.
    pub tag: String,
    /// Properties shown, in order: `file.name` first, then `note.x`.
    pub columns: Vec<String>,
    /// Column headings (`displayName`), by property.
    pub names: Vec<(String, String)>,
    /// Property and ascending.
    pub sort: Option<(String, bool)>,
}

/// `body_type` → `Body Type`.
pub fn humanise(field: &str) -> String {
    field
        .split(['_', '-', ' '])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Every tag in `rows` with its note count, by name.
pub fn tag_counts(rows: &[Row]) -> Vec<(String, usize)> {
    let mut m: std::collections::BTreeMap<&str, usize> = Default::default();
    for r in rows {
        for t in &r.tags {
            *m.entry(t.as_str()).or_default() += 1;
        }
    }
    m.into_iter().map(|(t, n)| (t.to_string(), n)).collect()
}

fn has_tag(r: &Row, tag: &str) -> bool {
    r.tags.iter().any(|t| t == tag || t.strip_prefix(tag).is_some_and(|rest| rest.starts_with('/')))
}

/// The frontmatter fields (`note.x`) of the notes tagged `tag`, in the
/// order they first appear (notes taken by path).
pub fn fields_for_tag(rows: &[Row], tag: &str) -> Vec<String> {
    let mut tagged: Vec<&Row> = rows.iter().filter(|r| has_tag(r, tag)).collect();
    tagged.sort_by(|a, b| a.rel.cmp(&b.rel));
    let mut out: Vec<String> = Vec::new();
    for r in tagged {
        for k in &r.keys {
            let full = format!("note.{k}");
            if !SKIP_FIELDS.contains(&k.to_lowercase().as_str()) && !out.contains(&full) {
                out.push(full);
            }
        }
    }
    out
}

/// Quote a YAML scalar unless it is plainly safe.
fn yaml_scalar(s: &str) -> String {
    let plain = !s.is_empty()
        && s.chars().all(|c| c.is_alphanumeric() || " _-./()".contains(c))
        && !s.starts_with(' ')
        && !s.ends_with(' ')
        && !matches!(s, "true" | "false" | "null" | "~");
    if plain {
        s.to_string()
    } else {
        format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

/// `note.x` → `x` (how Obsidian writes `order` and `sort`).
fn short_prop(p: &str) -> &str {
    p.strip_prefix("note.").unwrap_or(p)
}

impl TableView {
    /// A new view of the notes tagged `tag`: the name, then every field
    /// they use, with readable headings.
    pub fn new(tag: &str, rows: &[Row]) -> TableView {
        let tag = tag.trim_start_matches('#').to_lowercase();
        let mut v = TableView { columns: vec!["file.name".into()], names: Vec::new(), sort: None, tag: tag.clone() };
        for f in fields_for_tag(rows, &tag) {
            v.add_column(&f);
        }
        v
    }

    /// The view in a `.base` file, if it has this simple shape.
    pub fn read(text: &str) -> Option<TableView> {
        let y = parse_yaml(text);
        let Yaml::Map(top) = &y else { return None };
        if top.iter().any(|(k, _)| !matches!(k.as_str(), "filters" | "properties" | "views")) {
            return None;
        }
        let f = match y.get("filters")? {
            Yaml::Map(m) if m.len() == 1 && m[0].0 == "and" && m[0].1.list().len() == 1 => m[0].1.list()[0].str()?,
            f => f.str()?,
        };
        let tag = unquote(f.trim().strip_prefix("file.hasTag(")?.strip_suffix(')')?);
        if tag.is_empty() || tag.contains(['"', ',']) {
            return None;
        }
        let mut names = Vec::new();
        match y.get("properties") {
            None => {}
            Some(Yaml::Map(m)) => {
                for (k, v) in m {
                    let Yaml::Map(inner) = v else { return None };
                    if inner.len() != 1 {
                        return None;
                    }
                    names.push((full_prop(k), v.get("displayName")?.str()?.to_string()));
                }
            }
            _ => return None,
        }
        let [view] = y.get("views")?.list() else { return None };
        let Yaml::Map(vm) = view else { return None };
        if vm.iter().any(|(k, _)| !matches!(k.as_str(), "type" | "name" | "order" | "sort" | "columnSize")) {
            return None;
        }
        if view.get("type").and_then(Yaml::str).is_some_and(|t| t != "table") {
            return None;
        }
        let columns: Vec<String> = view.get("order")?.list().iter().map(|o| o.str().map(full_prop)).collect::<Option<_>>()?;
        let sort = match view.get("sort").map(Yaml::list).unwrap_or(&[]) {
            [] => None,
            [s] => {
                let asc = !s.get("direction").and_then(Yaml::str).is_some_and(|d| d.eq_ignore_ascii_case("DESC"));
                Some((full_prop(s.get("property")?.str()?), asc))
            }
            _ => return None,
        };
        Some(TableView { tag: tag.trim_start_matches('#').to_lowercase(), columns, names, sort })
    }

    /// As a `.base` file, laid out as Obsidian writes it.
    pub fn write(&self) -> String {
        let mut s = format!("filters:\n  and:\n    - file.hasTag({})\n", yaml_scalar_quoted(&self.tag));
        if !self.names.is_empty() {
            s.push_str("properties:\n");
            for (p, n) in &self.names {
                s.push_str(&format!("  {}:\n    displayName: {}\n", yaml_scalar(p), yaml_scalar(n)));
            }
        }
        s.push_str("views:\n  - type: table\n    name: Table\n    order:\n");
        for c in &self.columns {
            s.push_str(&format!("      - {}\n", yaml_scalar(short_prop(c))));
        }
        if let Some((p, asc)) = &self.sort {
            s.push_str(&format!(
                "    sort:\n      - property: {}\n        direction: {}\n",
                yaml_scalar(short_prop(p)),
                if *asc { "ASC" } else { "DESC" }
            ));
        }
        s
    }

    /// Show `prop` as the last column, headed by its readable name.
    pub fn add_column(&mut self, prop: &str) {
        if self.columns.iter().any(|c| c == prop) {
            return;
        }
        self.columns.push(prop.to_string());
        let field = short_prop(prop);
        let label = humanise(field);
        if prop.starts_with("note.") && label != field && !self.names.iter().any(|(p, _)| p == prop) {
            self.names.push((prop.to_string(), label));
        }
    }

    /// Hide `prop` (the name column stays).
    pub fn remove_column(&mut self, prop: &str) {
        if prop != "file.name" {
            self.columns.retain(|c| c != prop);
        }
    }

    /// Move column `i` by `by` places (the name column stays first).
    pub fn move_column(&mut self, i: usize, by: isize) {
        let j = i as isize + by;
        if i == 0 || j < 1 || j as usize >= self.columns.len() || i >= self.columns.len() {
            return;
        }
        self.columns.swap(i, j as usize);
    }

    /// A click on a column heading: sort by it, or reverse its sort.
    pub fn sort_by(&mut self, prop: &str) {
        self.sort = match &self.sort {
            Some((p, asc)) if p == prop => Some((p.clone(), !asc)),
            _ => Some((prop.to_string(), true)),
        };
    }
}

/// A tag inside `file.hasTag("…")`.
fn yaml_scalar_quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOVIES: &str = "filters:\n  and:\n    - file.hasTag(\"movie\")\n    - file.folder != \"3. Templates\"\nproperties:\n  note.last_watched:\n    displayName: Last Watched\nviews:\n  - type: cards\n    name: Cards\n    order:\n      - title\n      - genres\n    sort:\n      - property: last_watched\n        direction: DESC\n    image: note.backdrop\n    imageFit: \"\"\n  - type: table\n    name: Table\n    order:\n      - file.name\n      - last_watched\n    groupBy:\n      property: note.type\n      direction: ASC\n    summaries:\n      note.last_watched: Latest\n";

    fn row(rel: &str, props: &[(&str, Val)], tags: &[&str]) -> Row {
        Row {
            path: PathBuf::from("/v").join(rel),
            rel: rel.into(),
            props: props.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
            keys: props.iter().map(|(k, _)| k.to_string()).collect(),
            tags: tags.iter().map(|t| t.to_string()).collect(),
            mtime: String::new(),
            ctime: String::new(),
            size: 0,
        }
    }

    #[test]
    fn yaml_subset() {
        let y = parse_yaml(MOVIES);
        assert_eq!(y.get("filters").unwrap().get("and").unwrap().list().len(), 2);
        let views = y.get("views").unwrap().list();
        assert_eq!(views[0].get("type").and_then(Yaml::str), Some("cards"));
        assert_eq!(views[0].get("sort").unwrap().list()[0].get("direction").and_then(Yaml::str), Some("DESC"));
        assert_eq!(views[0].get("imageFit"), Some(&Yaml::Str(String::new())));
        assert_eq!(parse_yaml("a: [x, \"y z\"]").get("a"), Some(&Yaml::List(vec![Yaml::Str("x".into()), Yaml::Str("y z".into())])));
    }

    #[test]
    fn expressions() {
        let r = row(
            "1. Notes/Movies/Heat.md",
            &[("year", Val::Num(1995.0)), ("genres", Val::List(vec![Val::Str("Crime".into()), Val::Str("Drama".into())])), ("seen", Val::Bool(true))],
            &["movie", "media/film"],
        );
        let t = |s: &str| eval(&parse_expr(s).unwrap(), &r).unwrap().truthy();
        assert!(t("file.hasTag(\"movie\")"));
        assert!(t("file.hasTag(\"media\")"));
        assert!(!t("file.hasTag(\"show\")"));
        assert!(t("file.inFolder(\"1. Notes\")"));
        assert!(t("file.folder != \"3. Templates\""));
        assert!(t("note.year >= 1990 && year < 2000"));
        assert!(t("genres.contains(\"drama\") || false"));
        assert!(t("!(seen == false)"));
        assert!(t("file.name == \"Heat.md\""));
        assert!(parse_expr("file.hasTag(").is_err());
        assert!(eval(&parse_expr("note.x.frobnicate()").unwrap(), &r).is_err());
    }

    #[test]
    fn evaluates_views() {
        let b = parse(MOVIES);
        assert!(b.warnings.is_empty(), "{:?}", b.warnings);
        assert_eq!(b.views.len(), 2);
        assert_eq!(b.views[0].kind, Kind::Cards);
        let rows = vec![
            row("Movies/A.md", &[("title", Val::Str("Alpha".into())), ("last_watched", Val::Str("2025-01-01".into())), ("type", Val::Str("movie".into())), ("backdrop", Val::Str("a.jpg".into()))], &["movie"]),
            row("Movies/B.md", &[("title", Val::Str("Beta".into())), ("last_watched", Val::Str("2025-06-01".into())), ("type", Val::Str("doc".into()))], &["movie"]),
            row("3. Templates/Movie.md", &[], &["movie"]),
            row("Shows/S.md", &[], &["show"]),
        ];
        let cards = b.evaluate(0, &rows);
        assert_eq!(cards.count, 2);
        let titles: Vec<_> = cards.groups[0].rows.iter().map(|r| r.cells[0].clone()).collect();
        assert_eq!(titles, ["Beta", "Alpha"]); // last watched, newest first
        assert_eq!(cards.groups[0].rows[1].image.as_deref(), Some("a.jpg"));
        let table = b.evaluate(1, &rows);
        assert_eq!(table.labels, ["Name", "Last Watched"]);
        let groups: Vec<_> = table.groups.iter().map(|g| g.label.clone().unwrap()).collect();
        assert_eq!(groups, ["doc", "movie"]);
        assert_eq!(table.summaries, [None, Some("Latest: 2025-06-01".into())]);
    }


    #[test]
    fn table_views() {
        let rows = vec![
            row("Cars/B.md", &[("make", Val::Str("Kia".into())), ("purchase_date", Val::Str("2025-08-14".into())), ("tags", Val::Null)], &["vehicle"]),
            row("Cars/A.md", &[("year", Val::Num(2012.0))], &["vehicle/car"]),
            row("Other.md", &[("rating", Val::Num(5.0))], &["movie"]),
        ];
        assert_eq!(humanise("body_type"), "Body Type");
        assert_eq!(tag_counts(&rows), [("movie".into(), 1), ("vehicle".into(), 1), ("vehicle/car".into(), 1)]);
        let mut v = TableView::new("#Vehicle", &rows);
        assert_eq!(v.columns, ["file.name", "note.year", "note.make", "note.purchase_date"]);
        assert_eq!(v.names, [("note.year".into(), "Year".into()), ("note.make".into(), "Make".into()), ("note.purchase_date".into(), "Purchase Date".into())]);
        v.sort_by("note.purchase_date");
        v.sort_by("note.purchase_date");
        assert_eq!(v.sort, Some(("note.purchase_date".into(), false)));
        v.move_column(3, -1);
        v.move_column(1, -1); // can't pass the name
        v.remove_column("note.year");
        v.remove_column("file.name");
        assert_eq!(v.columns, ["file.name", "note.purchase_date", "note.make"]);
        let text = v.write();
        assert_eq!(TableView::read(&text), Some(v.clone()));
        let b = parse(&text);
        assert!(b.warnings.is_empty(), "{:?}", b.warnings);
        let out = b.evaluate(0, &rows);
        assert_eq!(out.labels, ["Name", "Purchase Date", "Make"]);
        assert_eq!(out.count, 2);
        assert_eq!(out.groups[0].rows[0].cells[0], "B"); // dated first, newest first
        // Other shapes aren't table views.
        assert_eq!(TableView::read(MOVIES), None);
        assert_eq!(TableView::read("filters:\n  and:\n    - file.hasTag(\"a\")\n    - file.inFolder(\"x\")\nviews:\n  - type: table\n    order:\n      - file.name\n"), None);
        // Obsidian's own layout of the same thing reads.
        let o = TableView::read("filters:\n  and:\n    - file.hasTag(\"vehicle\")\nviews:\n  - type: table\n    name: Table\n    order:\n      - file.name\n      - make\n    sort:\n      - property: make\n        direction: ASC\n    columnSize:\n      file.name: 200\n").unwrap();
        assert_eq!(o.columns, ["file.name", "note.make"]);
        assert_eq!(o.sort, Some(("note.make".into(), true)));
    }
    #[test]
    fn summaries() {
        let v = vec![Val::Num(1.0), Val::Num(4.0), Val::Null, Val::Num(4.0)];
        assert_eq!(summary("Average", v.clone()), "3");
        assert_eq!(summary("Sum", v.clone()), "9");
        assert_eq!(summary("Median", v.clone()), "4");
        assert_eq!(summary("Empty", v.clone()), "1");
        assert_eq!(summary("Unique", v), "2");
    }
}
