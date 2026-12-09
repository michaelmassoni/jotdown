//! A small YAML-subset reader for note frontmatter ("properties"), enough to
//! show them as a table: `key: value`, `key: [a, b]`, and block lists
//!
//! ```yaml
//! tags:
//!   - address
//! ```
//!
//! Anything it doesn't understand is shown as text, never rewritten: the
//! editor only ever edits the raw lines.

/// One list item (or the value of a scalar) and the 0-based line it is on.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub text: String,
    pub line: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Empty,
    Text(String),
    /// `own_lines` is true for a block list (one `- item` per line), false
    /// for an inline `[a, b]` list.
    List { items: Vec<Item>, own_lines: bool },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Property {
    pub key: String,
    pub value: Value,
    /// 0-based line of `key:`.
    pub line: usize,
    /// Last line belonging to this property (block list items).
    pub last_line: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Frontmatter {
    /// 0-based line of the closing `---` / `...`.
    pub close_line: usize,
    pub props: Vec<Property>,
}

/// How a value should be presented.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Tags,
    List,
    Date,
    DateTime,
    Number,
    Bool,
    Link,
    Text,
    Empty,
}

fn unquote(s: &str) -> &str {
    let s = s.trim();
    for q in ['"', '\''] {
        if s.len() >= 2 && s.starts_with(q) && s.ends_with(q) {
            return &s[1..s.len() - 1];
        }
    }
    s
}

/// Parse the frontmatter at the start of `text`, if it has one (a first
/// line of `---` and a closing `---` or `...`).
pub fn parse(text: &str) -> Option<Frontmatter> {
    let mut lines = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l));
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    let mut props: Vec<Property> = Vec::new();
    for (i, line) in lines.enumerate() {
        let n = i + 1;
        if matches!(line.trim_end(), "---" | "...") {
            return Some(Frontmatter {
                close_line: n,
                props,
            });
        }
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(item) = trimmed.strip_prefix('-').filter(|r| r.is_empty() || r.starts_with(' ')) {
            // Block list item belongs to the previous key.
            if let Some(p) = props.last_mut() {
                let item = Item {
                    text: unquote(item).to_string(),
                    line: n,
                };
                match &mut p.value {
                    Value::List {
                        items,
                        own_lines: true,
                    } => items.push(item),
                    Value::Empty => {
                        p.value = Value::List {
                            items: vec![item],
                            own_lines: true,
                        }
                    }
                    _ => continue,
                }
                p.last_line = n;
            }
            continue;
        }
        if line.starts_with([' ', '\t']) {
            // Continuation of a multi-line value; keep it visible.
            if let Some(Property {
                value: Value::Text(t),
                last_line,
                ..
            }) = props.last_mut()
            {
                t.push(' ');
                t.push_str(trimmed);
                *last_line = n;
            }
            continue;
        }
        let Some((key, rest)) = line.split_once(':') else {
            props.push(Property {
                key: trimmed.to_string(),
                value: Value::Empty,
                line: n,
                last_line: n,
            });
            continue;
        };
        let rest = rest.trim();
        let value = if rest.is_empty() {
            Value::Empty
        } else if let Some(inner) = rest.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            Value::List {
                items: inner
                    .split(',')
                    .map(unquote)
                    .filter(|s| !s.is_empty())
                    .map(|s| Item {
                        text: s.to_string(),
                        line: n,
                    })
                    .collect(),
                own_lines: false,
            }
        } else {
            Value::Text(unquote(rest).to_string())
        };
        props.push(Property {
            key: unquote(key).to_string(),
            value,
            line: n,
            last_line: n,
        });
    }
    None
}

fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            _ => c.is_ascii_digit(),
        })
}

impl Property {
    pub fn kind(&self) -> Kind {
        match &self.value {
            Value::Empty => Kind::Empty,
            Value::List { .. } => {
                if matches!(
                    self.key.to_ascii_lowercase().as_str(),
                    "tags" | "tag" | "aliases" | "alias" | "cssclasses"
                ) {
                    Kind::Tags
                } else {
                    Kind::List
                }
            }
            Value::Text(t) => {
                if is_date(t) {
                    Kind::Date
                } else if t.len() >= 16 && is_date(&t[..10]) && matches!(t.as_bytes()[10], b'T' | b' ') {
                    Kind::DateTime
                } else if matches!(t.as_str(), "true" | "false") {
                    Kind::Bool
                } else if t.parse::<f64>().is_ok() {
                    Kind::Number
                } else if t.starts_with("http://") || t.starts_with("https://") || t.starts_with("[[") {
                    Kind::Link
                } else {
                    Kind::Text
                }
            }
        }
    }
}


// ----------------------------------------------------------- raw text ----
//
// The editor shows frontmatter as its YAML text, styled (fences dimmed, keys
// muted, tags as pills), with completion for keys and values.

/// A styled piece of raw frontmatter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// The opening `---` or closing `---` / `...` line.
    Fence,
    /// `key:` at the start of a line, colon included.
    Key,
    /// One tag in a `tags` value.
    Tag,
}

fn is_tag_key(key: &str) -> bool {
    matches!(key.trim().to_ascii_lowercase().as_str(), "tags" | "tag")
}

/// Keys whose values are lists of names (tags, aliases...).
fn is_list_key(key: &str) -> bool {
    matches!(
        key.trim().to_ascii_lowercase().as_str(),
        "tags" | "tag" | "aliases" | "alias" | "cssclasses"
    )
}

/// The byte range of `s` inside `line` (at `base`) without surrounding
/// spaces or quotes; `None` if nothing is left.
fn item_range(line: &str, start: usize, end: usize, base: usize) -> Option<std::ops::Range<usize>> {
    let s = &line[start..end];
    let lead = s.len() - s.trim_start().len();
    let t = s.trim();
    let inner = unquote(t);
    if inner.is_empty() {
        return None;
    }
    let q = if inner.len() < t.len() { 1 } else { 0 };
    let a = base + start + lead + q;
    Some(a..a + inner.len())
}

/// Styled ranges (byte offsets) in `fm`, the frontmatter block from its
/// opening `---` through its closing line.
pub fn parts(fm: &str) -> Vec<(std::ops::Range<usize>, Part)> {
    let mut out = Vec::new();
    let mut pos = 0;
    let mut key_is_tags = false;
    for (i, raw) in fm.split_inclusive('\n').enumerate() {
        let base = pos;
        pos += raw.len();
        let line = raw.trim_end_matches(['\n', '\r']);
        let t = line.trim_end();
        if i == 0 || matches!(t, "---" | "...") {
            if !t.is_empty() {
                out.push((base..base + t.len(), Part::Fence));
            }
            continue;
        }
        if line.starts_with([' ', '\t']) {
            // `  - tag` under a tags key.
            let lead = line.len() - line.trim_start().len();
            if key_is_tags
                && let Some(rest) = line[lead..].strip_prefix('-')
                && (rest.is_empty() || rest.starts_with(' '))
                && let Some(r) = item_range(line, lead + 1, line.len(), base)
            {
                out.push((r, Part::Tag));
            }
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        let Some(colon) = line.find(':') else {
            key_is_tags = false;
            continue;
        };
        out.push((base..base + colon + 1, Part::Key));
        key_is_tags = is_tag_key(&line[..colon]);
        if !key_is_tags {
            continue;
        }
        // Inline value: `[a, b]`, `a, b` or `a`.
        let mut start = colon + 1;
        let mut end = line.len();
        let v = line[start..].trim();
        if v.starts_with('[') {
            start = line[start..].find('[').map_or(start, |k| start + k + 1);
            end = line.rfind(']').filter(|&k| k >= start).unwrap_or(end);
        }
        let mut s = start;
        for piece in line[start..end].split(',') {
            if let Some(r) = item_range(line, s, s + piece.len(), base) {
                out.push((r, Part::Tag));
            }
            s += piece.len() + 1;
        }
    }
    out
}

/// What to complete at a cursor in the frontmatter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Complete {
    /// A key, at the start of a line.
    Key,
    /// A value for this key.
    Value(String),
}

/// What to complete with the cursor at byte `col` of line `line` (0-based)
/// of frontmatter `lines` (opening `---` first), and the byte in that line
/// where the typed query starts. `None` on fences, comments and nested text.
pub fn completion_at(lines: &[&str], line: usize, col: usize) -> Option<(Complete, usize)> {
    if line == 0 {
        return None;
    }
    let l = lines.get(line)?;
    let before = l.get(..col)?;
    if matches!(l.trim_end(), "---" | "...") || before.trim_start().starts_with('#') {
        return None;
    }
    let lead = before.len() - before.trim_start().len();
    if lead > 0 {
        // `  - item`: a value for the nearest key above.
        let rest = before[lead..].strip_prefix("- ")?;
        let start = col - rest.len() + (rest.len() - rest.trim_start().len());
        let key = lines[1..line]
            .iter()
            .rev()
            .find(|k| !k.starts_with([' ', '\t', '#', '-']) && !k.trim().is_empty())?;
        let (key, _) = key.split_once(':')?;
        return Some((Complete::Value(unquote(key).to_string()), start));
    }
    let Some(colon) = before.find(':') else {
        return Some((Complete::Key, 0));
    };
    let key = unquote(&before[..colon]).to_string();
    let after = &before[colon + 1..];
    if !after.is_empty() && !after.starts_with(' ') {
        return None; // `http:` and the like
    }
    // After `[` or a comma in a list, else after the colon.
    let mut start = colon + 1;
    if (after.trim_start().starts_with('[') || (is_list_key(&key) && after.contains(',')))
        && let Some(k) = after.rfind(['[', ','])
    {
        start = colon + 1 + k + 1;
    }
    let rest = &before[start..];
    Some((Complete::Value(key), start + rest.len() - rest.trim_start().len()))
}

/// Keys offered even before the vault uses them.
const COMMON_KEYS: &[&str] = &[
    "tags", "aliases", "title", "created", "updated", "date", "description", "author", "status",
    "cssclasses",
];

fn is_date_key(key: &str) -> bool {
    matches!(
        key.trim().to_ascii_lowercase().as_str(),
        "created" | "updated" | "modified" | "date" | "due" | "published" | "start" | "end"
    )
}

/// Keys and values used across a vault's frontmatter, for completion.
#[derive(Clone, Debug, Default)]
pub struct Index {
    keys: std::collections::HashMap<String, u32>,
    /// Lower-cased key -> value -> uses.
    values: std::collections::HashMap<String, std::collections::HashMap<String, u32>>,
}

impl Index {
    /// Count the keys and values of one note's text (no-op without
    /// frontmatter).
    pub fn add_note(&mut self, text: &str) {
        let Some(fm) = parse(text) else { return };
        for p in &fm.props {
            if p.key.is_empty() {
                continue;
            }
            *self.keys.entry(p.key.clone()).or_default() += 1;
            let vals = self.values.entry(p.key.to_lowercase()).or_default();
            let mut add = |v: &str| {
                if !v.is_empty() && v.len() <= 80 {
                    *vals.entry(v.to_string()).or_default() += 1;
                }
            };
            match &p.value {
                Value::Empty => {}
                Value::Text(t) if is_list_key(&p.key) => t.split(',').map(unquote).for_each(&mut add),
                Value::Text(t) => add(t),
                Value::List { items, .. } => items.iter().for_each(|i| add(&i.text)),
            }
        }
    }

    /// Up to `limit` suggestions for `what`, best first, given the typed
    /// `query` and today's date (`YYYY-MM-DD`).
    pub fn suggest(&self, what: &Complete, query: &str, today: &str, limit: usize) -> Vec<String> {
        let q = query.trim();
        let mut cands: Vec<(String, u32)> = match what {
            Complete::Key => {
                let mut m = self.keys.clone();
                for k in COMMON_KEYS {
                    if !m.keys().any(|x| x.eq_ignore_ascii_case(k)) {
                        m.insert(k.to_string(), 0);
                    }
                }
                m.into_iter().collect()
            }
            Complete::Value(key) => {
                let mut m = self.values.get(&key.to_lowercase()).cloned().unwrap_or_default();
                let dates = m.keys().filter(|v| is_date(v)).count();
                if is_date_key(key) || dates * 2 > m.len() && dates > 0 {
                    // Today first.
                    m.insert(today.to_string(), u32::MAX);
                }
                if m.keys().any(|v| v == "true" || v == "false") {
                    m.entry("true".into()).or_insert(0);
                    m.entry("false".into()).or_insert(0);
                }
                m.into_iter().collect()
            }
        };
        let mut scored: Vec<(i64, u32, String)> = cands
            .drain(..)
            .filter(|(c, _)| !c.eq_ignore_ascii_case(q) || matches!(what, Complete::Key))
            .filter_map(|(c, n)| {
                let s = if q.is_empty() { 0 } else { crate::search::fuzzy_score(q, &c)? };
                Some((s, n, c))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then_with(|| a.2.cmp(&b.2)));
        scored.truncate(limit);
        scored.into_iter().map(|(_, _, c)| c).collect()
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_obsidian_style() {
        let text = "---\ntags:\n  - address\n  - \"home\"\nfull_address: 1/5 Poinciana Street\nmove_in: 2018-02-01\nrent: 0\ndone: true\naliases: [a, 'b']\nempty:\n\n---\nbody\n";
        let fm = parse(text).unwrap();
        assert_eq!(fm.close_line, 11);
        let keys: Vec<_> = fm.props.iter().map(|p| p.key.as_str()).collect();
        assert_eq!(
            keys,
            ["tags", "full_address", "move_in", "rent", "done", "aliases", "empty"]
        );
        let tags = &fm.props[0];
        assert_eq!(tags.kind(), Kind::Tags);
        assert_eq!(tags.last_line, 3);
        let Value::List { items, own_lines } = &tags.value else {
            panic!()
        };
        assert!(own_lines);
        assert_eq!(items[1], Item { text: "home".into(), line: 3 });
        assert_eq!(fm.props[1].kind(), Kind::Text);
        assert_eq!(fm.props[2].kind(), Kind::Date);
        assert_eq!(fm.props[3].kind(), Kind::Number);
        assert_eq!(fm.props[4].kind(), Kind::Bool);
        assert_eq!(fm.props[5].kind(), Kind::Tags);
        assert_eq!(fm.props[6].kind(), Kind::Empty);
    }

    #[test]
    fn requires_open_and_close() {
        assert!(parse("tags: a\n").is_none());
        assert!(parse("---\ntags: a\n").is_none());
        assert_eq!(parse("---\n...\n").unwrap().props, vec![]);
    }

    fn styled(fm: &str) -> Vec<(&str, Part)> {
        parts(fm).into_iter().map(|(r, p)| (&fm[r], p)).collect()
    }

    #[test]
    fn styles_raw_text() {
        let fm = "---\ntags: [phone, \"graphene os\"]\ncreated: 2026-11-02\nother:\n  - x\nlist:\n  - a\ntag:\n  - one\n  - 'two'\n# note\n---";
        assert_eq!(
            styled(fm),
            [
                ("---", Part::Fence),
                ("tags:", Part::Key),
                ("phone", Part::Tag),
                ("graphene os", Part::Tag),
                ("created:", Part::Key),
                ("other:", Part::Key),
                ("list:", Part::Key),
                ("tag:", Part::Key),
                ("one", Part::Tag),
                ("two", Part::Tag),
                ("---", Part::Fence),
            ]
        );
        assert_eq!(styled("---\ntags: a, b\n..."), [
            ("---", Part::Fence),
            ("tags:", Part::Key),
            ("a", Part::Tag),
            ("b", Part::Tag),
            ("...", Part::Fence),
        ]);
    }

    #[test]
    fn completion_context() {
        let lines = ["---", "tit", "tags: [a, ph", "tags:", "  - gr", "created: ", "url: http://x", "---"];
        let at = |l: usize, c: usize| completion_at(&lines, l, c);
        assert_eq!(at(0, 2), None);
        assert_eq!(at(1, 3), Some((Complete::Key, 0)));
        assert_eq!(at(2, 12), Some((Complete::Value("tags".into()), 10)));
        assert_eq!(at(4, 6), Some((Complete::Value("tags".into()), 4)));
        assert_eq!(at(5, 9), Some((Complete::Value("created".into()), 9)));
        assert_eq!(at(6, 13), Some((Complete::Value("url".into()), 5)));
        assert_eq!(at(7, 3), None);
    }

    #[test]
    fn index_suggestions() {
        let mut ix = Index::default();
        ix.add_note("---\ntags: [phone, home]\ndone: true\n---\n");
        ix.add_note("---\ntags:\n  - phone\ncreated: 2026-01-01\n---\n");
        let s = |w: Complete, q: &str| ix.suggest(&w, q, "2026-12-09", 5);
        assert_eq!(s(Complete::Value("tags".into()), ""), ["phone", "home"]);
        assert_eq!(s(Complete::Value("Tags".into()), "ho"), ["home", "phone"]);
        assert_eq!(s(Complete::Value("created".into()), "")[0], "2026-12-09");
        assert_eq!(s(Complete::Value("done".into()), ""), ["true", "false"]);
        let keys = s(Complete::Key, "ta");
        assert_eq!(keys[0], "tags");
        assert!(s(Complete::Key, "aut").contains(&"author".to_string()));
    }
}
