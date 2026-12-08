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
}
