//! Templates: notes in the templates folder inserted into the open note,
//! Obsidian-style. `{{title}}`, `{{date}}`, `{{time}}` and
//! `{{date:YYYY-MM-DD}}` / `{{time:HH:mm}}` (Moment.js-style formats) are
//! filled in, and a template's frontmatter is merged into the note's.

use std::path::{Path, PathBuf};

/// The moment a template is inserted.
#[derive(Clone, Copy, Debug)]
pub struct Now {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    /// 1 = Monday ... 7 = Sunday.
    pub weekday: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October",
    "November", "December",
];
const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// Format `now` with a Moment.js-style format (`YYYY`, `YY`, `MMMM`,
/// `MMM`, `MM`, `M`, `DD`, `D`, `Do`, `dddd`, `ddd`, `HH`, `H`, `hh`,
/// `h`, `mm`, `ss`, `A`, `a`; `[text]` is literal).
pub fn format(now: &Now, fmt: &str) -> String {
    const TOKENS: [&str; 19] = [
        "YYYY", "YY", "MMMM", "MMM", "MM", "M", "DD", "Do", "D", "dddd", "ddd", "HH", "H", "hh", "h", "mm", "ss", "A",
        "a",
    ];
    let mut out = String::new();
    let mut f = fmt;
    let h12 = if now.hour.is_multiple_of(12) { 12 } else { now.hour % 12 };
    while !f.is_empty() {
        if let Some(rest) = f.strip_prefix('[') {
            let end = rest.find(']').unwrap_or(rest.len());
            out.push_str(&rest[..end]);
            f = rest.get(end + 1..).unwrap_or("");
            continue;
        }
        let Some(tok) = TOKENS.iter().find(|t| f.starts_with(**t)) else {
            let c = f.chars().next().unwrap_or(' ');
            out.push(c);
            f = &f[c.len_utf8()..];
            continue;
        };
        f = &f[tok.len()..];
        let m = (now.month.clamp(1, 12) - 1) as usize;
        let d = (now.weekday.clamp(1, 7) - 1) as usize;
        out.push_str(&match *tok {
            "YYYY" => format!("{:04}", now.year),
            "YY" => format!("{:02}", now.year % 100),
            "MMMM" => MONTHS[m].to_string(),
            "MMM" => MONTHS[m][..3].to_string(),
            "MM" => format!("{:02}", now.month),
            "M" => now.month.to_string(),
            "DD" => format!("{:02}", now.day),
            "Do" => {
                let suffix = match (now.day % 10, now.day % 100) {
                    (_, 11..=13) => "th",
                    (1, _) => "st",
                    (2, _) => "nd",
                    (3, _) => "rd",
                    _ => "th",
                };
                format!("{}{suffix}", now.day)
            }
            "D" => now.day.to_string(),
            "dddd" => DAYS[d].to_string(),
            "ddd" => DAYS[d][..3].to_string(),
            "HH" => format!("{:02}", now.hour),
            "H" => now.hour.to_string(),
            "hh" => format!("{h12:02}"),
            "h" => h12.to_string(),
            "mm" => format!("{:02}", now.minute),
            "ss" => format!("{:02}", now.second),
            "A" => (if now.hour < 12 { "AM" } else { "PM" }).to_string(),
            _ => (if now.hour < 12 { "am" } else { "pm" }).to_string(),
        });
    }
    out
}

/// Fill in `{{title}}`, `{{date}}`, `{{time}}`, `{{date:FMT}}` and
/// `{{time:FMT}}`. Other `{{...}}` are left alone.
pub fn render(text: &str, title: &str, now: &Now) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("{{") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        let Some(end) = after.find("}}") else {
            out.push_str(&rest[at..]);
            return out;
        };
        let inner = after[..end].trim();
        let (name, fmt) = match inner.split_once(':') {
            Some((n, f)) => (n.trim(), Some(f.trim())),
            None => (inner, None),
        };
        let value = match name.to_ascii_lowercase().as_str() {
            "title" => Some(title.to_string()),
            "date" => Some(format(now, fmt.unwrap_or("YYYY-MM-DD"))),
            "time" => Some(format(now, fmt.unwrap_or("HH:mm"))),
            _ => None,
        };
        match value {
            Some(v) => out.push_str(&v),
            None => out.push_str(&rest[at..at + 2 + end + 2]),
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    out
}

/// Split `text` into its frontmatter lines (between the fences, if any)
/// and the body after them.
pub fn split(text: &str) -> (Option<&str>, &str) {
    let n = crate::markdown::frontmatter_len(text);
    if n == 0 {
        return (None, text);
    }
    let inner_start = text.find('\n').map_or(n, |i| i + 1);
    let close = text[..n].trim_end_matches('\n').rfind('\n').map_or(inner_start, |i| i + 1);
    (Some(&text[inner_start..close.max(inner_start)]), &text[n..])
}

/// The top-level keys in frontmatter lines.
fn keys(fm: &str) -> Vec<String> {
    fm.lines()
        .filter(|l| !l.starts_with([' ', '\t', '-', '#']))
        .filter_map(|l| l.split_once(':').map(|(k, _)| k.trim().to_lowercase()))
        .collect()
}

/// Frontmatter lines from a template that the note doesn't have yet: each
/// top-level key with its indented lines (e.g. a block list).
pub fn missing_properties(note_fm: &str, template_fm: &str) -> String {
    let have = keys(note_fm);
    let mut out = String::new();
    let mut keep = false;
    for l in template_fm.lines() {
        if !l.starts_with([' ', '\t', '-']) {
            keep = l.split_once(':').is_none_or(|(k, _)| !have.contains(&k.trim().to_lowercase()));
        }
        if keep {
            out.push_str(l);
            out.push('\n');
        }
    }
    out
}

/// The templates in `folder` (relative to `vault`): its notes, sorted by
/// name, with their display names.
pub fn list(vault: &Path, folder: &str) -> Vec<(String, PathBuf)> {
    let dir = vault.join(folder.trim_matches('/'));
    if !dir.starts_with(vault) || !dir.is_dir() {
        return Vec::new();
    }
    let mut out: Vec<(String, PathBuf)> = crate::vault::all_notes(&dir)
        .into_iter()
        .map(|p| {
            let rel = p.strip_prefix(&dir).unwrap_or(&p).with_extension("");
            (rel.to_string_lossy().into_owned(), p)
        })
        .collect();
    out.sort_by_key(|a| a.0.to_lowercase());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Now = Now { year: 2026, month: 12, day: 9, weekday: 3, hour: 14, minute: 5, second: 7 };

    #[test]
    fn formats_and_renders() {
        assert_eq!(format(&NOW, "YYYY-MM-DD"), "2026-12-09");
        assert_eq!(format(&NOW, "dddd, MMMM Do YYYY [at] h:mm A"), "Wednesday, December 9th 2026 at 2:05 PM");
        assert_eq!(
            render("# {{title}}\n{{date}} {{time}} {{date:ddd D MMM}} {{other}}", "Plan", &NOW),
            "# Plan\n2026-12-09 14:05 Wed 9 Dec {{other}}"
        );
    }

    #[test]
    fn frontmatter_merge() {
        let t = "---\ntags:\n  - education\ninstitution: \n---\nBody\n";
        let (fm, body) = split(t);
        assert_eq!(fm, Some("tags:\n  - education\ninstitution: \n"));
        assert_eq!(body, "Body\n");
        assert_eq!(missing_properties("tags: [x]\n", fm.unwrap()), "institution: \n");
        assert_eq!(missing_properties("", fm.unwrap()), "tags:\n  - education\ninstitution: \n");
        assert_eq!(split("No frontmatter"), (None, "No frontmatter"));
    }
}
