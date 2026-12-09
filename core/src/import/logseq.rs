//! Logseq graphs: `pages/` and `journals/` of outline-style markdown with
//! `key:: value` properties. Converted to plain notes: pages at the top
//! (`a___b.md` namespaces become folders), journals in `Daily/` named
//! `YYYY-MM-DD`, `assets/` as `attachments/`, page properties as YAML
//! frontmatter and journal links as `[[YYYY-MM-DD]]`.

use std::path::{Path, PathBuf};

/// Settings read from `logseq/config.edn`.
pub struct Ctx {
    /// `:journal/page-title-format`, e.g. `MMM do, yyyy`.
    pub title_format: String,
}

pub fn ctx(src: &Path) -> Ctx {
    let edn = std::fs::read_to_string(src.join("logseq/config.edn")).unwrap_or_default();
    let title_format = edn
        .find(":journal/page-title-format")
        .and_then(|at| {
            let rest = &edn[at..];
            let open = rest.find('"')? + 1;
            let close = rest[open..].find('"')? + open;
            Some(rest[open..close].to_string())
        })
        .unwrap_or_else(|| "MMM do, yyyy".into());
    Ctx { title_format }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Where a file of the graph goes, relative to the new folder; `None` to
/// leave it out (Logseq's own `logseq/` folder).
pub fn path(rel: &Path) -> Option<PathBuf> {
    let mut parts = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned());
    let first = parts.next()?;
    let rest: Vec<String> = parts.collect();
    match (first.as_str(), rest.as_slice()) {
        ("logseq", _) => None,
        ("pages", [file]) => {
            let (stem, ext) = file.rsplit_once('.').unwrap_or((file, "md"));
            // `a___b` (and older `a%2Fb`) are namespaces: `a/b`.
            let name = percent_decode(&stem.replace("___", "/"));
            let mut p: PathBuf = name.split('/').filter(|s| !s.is_empty()).collect();
            p.set_extension(ext);
            Some(p)
        }
        ("journals", [file]) => {
            let stem = file.strip_suffix(".md").unwrap_or(file);
            let date = stem.replace('_', "-");
            Some(PathBuf::from("Daily").join(format!("{date}.md")))
        }
        ("assets", _) => Some(std::iter::once("attachments".to_string()).chain(rest).collect()),
        _ => Some(rel.to_path_buf()),
    }
}

const MONTHS: [&str; 12] = [
    "january", "february", "march", "april", "may", "june", "july", "august", "september", "october",
    "november", "december",
];
const DAYS: [&str; 7] = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];

/// Parse `text` as a date written in Logseq's `format` (tokens `yyyy`,
/// `yy`, `MMMM`, `MMM`, `MM`, `M`, `dd`, `d`, `do`, `EEEE`, `EEE`, `E`),
/// giving `YYYY-MM-DD`.
pub fn parse_date(text: &str, format: &str) -> Option<String> {
    let (mut y, mut m, mut d) = (None, None, None);
    let mut s = text.trim();
    let mut f = format;
    let num = |s: &mut &str, max: usize| -> Option<u32> {
        let n = s.chars().take(max).take_while(char::is_ascii_digit).count();
        if n == 0 {
            return None;
        }
        let v = s[..n].parse().ok()?;
        *s = &s[n..];
        Some(v)
    };
    let word = |s: &mut &str, list: &[&str], short: bool| -> Option<u32> {
        let lower = s.to_lowercase();
        for (i, w) in list.iter().enumerate() {
            let w = if short { &w[..3] } else { w };
            if lower.starts_with(w) {
                *s = &s[w.len()..];
                return Some(i as u32 + 1);
            }
        }
        None
    };
    const TOKENS: [&str; 12] = ["yyyy", "yy", "MMMM", "MMM", "MM", "M", "dd", "do", "d", "EEEE", "EEE", "E"];
    while !f.is_empty() {
        let Some(tok) = TOKENS.iter().find(|t| f.starts_with(**t)) else {
            let c = f.chars().next()?;
            s = s.strip_prefix(c)?;
            f = &f[c.len_utf8()..];
            continue;
        };
        f = &f[tok.len()..];
        match *tok {
            "yyyy" => y = Some(num(&mut s, 4)?),
            "yy" => y = Some(2000 + num(&mut s, 2)?),
            "MMMM" => m = Some(word(&mut s, &MONTHS, false)?),
            "MMM" => m = Some(word(&mut s, &MONTHS, true)?),
            "MM" | "M" => m = Some(num(&mut s, 2)?),
            "dd" | "d" => d = Some(num(&mut s, 2)?),
            "do" => {
                d = Some(num(&mut s, 2)?);
                s = ["st", "nd", "rd", "th"].iter().find_map(|x| s.strip_prefix(x))?;
            }
            "EEEE" => {
                word(&mut s, &DAYS, false)?;
            }
            _ => {
                word(&mut s, &DAYS, true)?;
            }
        }
    }
    let (y, m, d) = (y?, m?, d?);
    (s.is_empty() && (1..=12).contains(&m) && (1..=31).contains(&d)).then(|| format!("{y:04}-{m:02}-{d:02}"))
}

/// `key:: value` (a Logseq property line), without a leading `- `.
fn property(line: &str) -> Option<(&str, &str)> {
    let t = line.trim_start().strip_prefix("- ").unwrap_or(line.trim_start());
    let (k, v) = t.split_once("::")?;
    (!k.is_empty() && k.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-')))
        .then(|| (k, v.trim()))
}

/// A YAML value for a list property (`[[a]], #b, c` → `[a, b, c]`).
fn yaml_list(v: &str) -> String {
    let items: Vec<String> = v
        .split(',')
        .map(|s| s.trim().trim_start_matches('#').trim_start_matches("[[").trim_end_matches("]]").trim())
        .filter(|s| !s.is_empty())
        .map(|s| if s.contains([':', '[', ']', '#', '"']) { format!("\"{}\"", s.replace('"', "'")) } else { s.to_string() })
        .collect();
    format!("[{}]", items.join(", "))
}

fn yaml_scalar(v: &str) -> String {
    if v.is_empty() || v.contains(": ") || v.starts_with(['[', '{', '#', '&', '*', '!', '|', '>', '"', '\'', '%', '@']) {
        format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        v.to_string()
    }
}

/// Convert one note's text. Block references (`((uuid))`) can't be
/// carried over; their count is returned.
pub fn text(src: &str, ctx: &Ctx) -> (String, usize) {
    let mut lines: Vec<&str> = src.lines().collect();
    // Page properties: the leading `key:: value` lines (bare, or as the
    // first block `- key:: value`).
    let mut props: Vec<(String, String)> = Vec::new();
    let mut body_start = 0;
    for (i, l) in lines.iter().enumerate() {
        let Some((k, v)) = property(l) else { break };
        if i > 0 && l.trim_start().starts_with("- ") {
            break; // a second block
        }
        let k = k.to_lowercase();
        if k == "id" || k == "collapsed" {
            body_start = i + 1;
            continue;
        }
        let (key, val) = match k.as_str() {
            "tags" => ("tags".to_string(), yaml_list(v)),
            "alias" => ("aliases".to_string(), yaml_list(v)),
            _ => (k.clone(), yaml_scalar(v)),
        };
        props.push((key, val));
        body_start = i + 1;
    }
    lines.drain(..body_start);
    // Block properties Logseq adds for its own use.
    lines.retain(|l| !property(l).is_some_and(|(k, _)| k == "id" || k == "collapsed"));
    let mut body = lines.join("\n");
    if src.ends_with('\n') {
        body.push('\n');
    }
    let body = body.trim_start_matches('\n').to_string();

    // `#[[multi word]]` → `#multi-word`; `[[<journal date>]]` → `[[YYYY-MM-DD]]`.
    let mut out = String::with_capacity(body.len());
    let mut rest = body.as_str();
    while let Some(at) = rest.find("[[") {
        let Some(close) = rest[at + 2..].find("]]") else { break };
        let inner = &rest[at + 2..at + 2 + close];
        let tagged = rest[..at].ends_with('#');
        out.push_str(&rest[..at]);
        if tagged {
            out.push_str(&inner.split_whitespace().collect::<Vec<_>>().join("-"));
        } else if let Some(date) = parse_date(inner, &ctx.title_format) {
            out.push_str(&format!("[[{date}]]"));
        } else {
            out.push_str(&rest[at..at + 2 + close + 2]);
        }
        rest = &rest[at + 2 + close + 2..];
    }
    out.push_str(rest);
    let refs = out.matches("((").count();

    if props.is_empty() {
        return (out, refs);
    }
    let mut fm = String::from("---\n");
    for (k, v) in props {
        fm.push_str(&format!("{k}: {v}\n"));
    }
    fm.push_str("---\n");
    (fm + &out, refs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        let p = |s: &str| path(Path::new(s));
        assert_eq!(p("pages/Work___Meetings.md"), Some(PathBuf::from("Work/Meetings.md")));
        assert_eq!(p("pages/a%2Fb.md"), Some(PathBuf::from("a/b.md")));
        assert_eq!(p("pages/Q%3A A.md"), Some(PathBuf::from("Q: A.md")));
        assert_eq!(p("journals/2026_12_09.md"), Some(PathBuf::from("Daily/2026-12-09.md")));
        assert_eq!(p("assets/img_1.png"), Some(PathBuf::from("attachments/img_1.png")));
        assert_eq!(p("logseq/config.edn"), None);
        assert_eq!(p("draws/x.excalidraw"), Some(PathBuf::from("draws/x.excalidraw")));
    }

    #[test]
    fn dates() {
        assert_eq!(parse_date("Dec 9th, 2026", "MMM do, yyyy").as_deref(), Some("2026-12-09"));
        assert_eq!(parse_date("Jan 1st, 2026", "MMM do, yyyy").as_deref(), Some("2026-01-01"));
        assert_eq!(parse_date("2026-12-09", "yyyy-MM-dd").as_deref(), Some("2026-12-09"));
        assert_eq!(parse_date("Wednesday, 09.12.2026", "EEEE, dd.MM.yyyy").as_deref(), Some("2026-12-09"));
        assert_eq!(parse_date("Project ideas", "MMM do, yyyy"), None);
        assert_eq!(parse_date("Dec 9th, 2026 notes", "MMM do, yyyy"), None);
    }

    #[test]
    fn converts_text() {
        let ctx = Ctx { title_format: "MMM do, yyyy".into() };
        let src = "title:: My Page\ntags:: [[a b]], #c\nalias:: Mine\n\n- Met on [[Dec 9th, 2026]] about #[[big plan]]\n  id:: 6571f0c2-1111-2222-3333-444455556666\n  collapsed:: true\n\t- see ((6571f0c2-aaaa))\n";
        let (out, refs) = text(src, &ctx);
        assert_eq!(
            out,
            "---\ntitle: My Page\ntags: [a b, c]\naliases: [Mine]\n---\n- Met on [[2026-12-09]] about #big-plan\n\t- see ((6571f0c2-aaaa))\n"
        );
        assert_eq!(refs, 1);
        // No properties: text only changes where it must.
        assert_eq!(text("- plain [[Page]]\n", &ctx).0, "- plain [[Page]]\n");
    }
}
