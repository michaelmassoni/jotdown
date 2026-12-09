//! Note search for the quick switcher: fuzzy matching on note paths and
//! plain substring matching on note contents.

use std::path::{Path, PathBuf};

/// Fuzzy-match `query` against `candidate` (case-insensitive subsequence).
/// Higher is better; `None` if not all query characters appear in order.
/// Rewards consecutive matches and matches at word starts, so "mtg"
/// finds "Meeting notes" and "pl" prefers "Plan" over "Apple".
pub fn fuzzy_score(query: &str, candidate: &str) -> Option<i64> {
    let q: Vec<char> = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    if q.is_empty() {
        return Some(0);
    }
    let cand: Vec<char> = candidate.chars().collect();
    let lower: Vec<char> = cand
        .iter()
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect();

    let mut score = 0i64;
    let mut qi = 0;
    let mut last_match: Option<usize> = None;
    for (i, &c) in lower.iter().enumerate() {
        if qi == q.len() {
            break;
        }
        if c != q[qi] {
            continue;
        }
        score += 10;
        let word_start = i == 0
            || matches!(cand[i - 1], ' ' | '/' | '-' | '_' | '.' | '(')
            || (cand[i].is_uppercase() && cand[i - 1].is_lowercase());
        if word_start {
            score += 20;
        }
        match last_match {
            Some(l) if l + 1 == i => score += 15,
            Some(l) => score -= (i - l - 1).min(10) as i64,
            None => score -= i.min(15) as i64,
        }
        last_match = Some(i);
        qi += 1;
    }
    if qi < q.len() {
        return None;
    }
    Some(score - (cand.len() as i64) / 8)
}

/// The first line of `text` containing `query` (case-insensitive), trimmed
/// to a short snippet around the match.
pub fn matching_line(text: &str, query: &str) -> Option<String> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    for line in text.lines() {
        let lower = line.to_lowercase();
        if let Some(pos) = lower.find(&q) {
            // Byte offsets in `lower` may differ from `line` for some
            // scripts; map via char index.
            let char_pos = lower[..pos].chars().count();
            let chars: Vec<char> = line.trim_end().chars().collect();
            let start = char_pos.saturating_sub(30);
            let end = (char_pos + q.chars().count() + 50).min(chars.len());
            let mut s: String = chars[start..end].iter().collect();
            s = s.trim().to_string();
            if start > 0 {
                s.insert(0, '…');
            }
            if end < chars.len() {
                s.push('…');
            }
            return Some(s);
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub path: PathBuf,
    pub score: i64,
    /// Set for content matches: the matching line.
    pub snippet: Option<String>,
}

/// Rank notes for `query`: name matches first (fuzzy, on the path relative
/// to `root` without `.md`), then content matches. `contents` is called
/// lazily per note only when content search is needed.
pub fn rank(
    root: &Path,
    notes: &[PathBuf],
    query: &str,
    mut contents: impl FnMut(&Path) -> Option<String>,
    limit: usize,
) -> Vec<Hit> {
    let mut hits: Vec<Hit> = notes
        .iter()
        .filter_map(|p| {
            let rel = p.strip_prefix(root).unwrap_or(p).with_extension("");
            let rel = rel.to_string_lossy();
            // Prefer matches in the file name over the folder part.
            let name = p
                .file_stem()
                .map(|n| n.to_string_lossy())
                .unwrap_or_default();
            let score = fuzzy_score(query, &name)
                .map(|s| s + 25)
                .max(fuzzy_score(query, &rel))?;
            Some(Hit {
                path: p.clone(),
                score,
                snippet: None,
            })
        })
        .collect();
    hits.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.path.cmp(&b.path)));
    hits.truncate(limit);

    if query.trim().chars().count() >= 2 && hits.len() < limit {
        for p in notes {
            if hits.len() >= limit {
                break;
            }
            if hits.iter().any(|h| &h.path == p) {
                continue;
            }
            if let Some(snippet) = contents(p).and_then(|t| matching_line(&t, query)) {
                hits.push(Hit {
                    path: p.clone(),
                    score: i64::MIN,
                    snippet: Some(snippet),
                });
            }
        }
    }
    hits
}

/// Find every non-overlapping occurrence of `needle` in `text` (find bar).
/// Returns `(start, end)` in **char** offsets, the unit GTK text buffers use.
/// Without `match_case`, characters are compared after simple lowercasing
/// (one char to one char, so offsets stay aligned).
pub fn find_all(text: &str, needle: &str, match_case: bool) -> Vec<(usize, usize)> {
    let fold = |c: char| {
        if match_case {
            return c;
        }
        let mut l = c.to_lowercase();
        match (l.next(), l.next()) {
            (Some(one), None) => one,
            _ => c,
        }
    };
    let n: Vec<char> = needle.chars().map(fold).collect();
    if n.is_empty() {
        return Vec::new();
    }
    let h: Vec<char> = text.chars().map(fold).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i + n.len() <= h.len() {
        if h[i] == n[0] && h[i..i + n.len()] == n[..] {
            out.push((i, i + n.len()));
            i += n.len();
        } else {
            i += 1;
        }
    }
    out
}

/// A note's tags, lower-cased and without `#`: its frontmatter `tags` (or
/// `tag`) values and inline `#tags` in the text (a `#` at the start of a
/// word, followed by letters, digits, `_`, `-` or `/`, not all digits).
pub fn note_tags(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |t: &str| {
        let t = t.trim().trim_start_matches('#').to_lowercase();
        if !t.is_empty() && !out.contains(&t) {
            out.push(t);
        }
    };
    if let Some(fm) = crate::frontmatter::parse(text) {
        for p in &fm.props {
            if !matches!(p.key.to_ascii_lowercase().as_str(), "tags" | "tag") {
                continue;
            }
            match &p.value {
                crate::frontmatter::Value::List { items, .. } => {
                    items.iter().for_each(|i| push(&i.text))
                }
                crate::frontmatter::Value::Text(t) => t.split([',', ' ']).for_each(&mut push),
                crate::frontmatter::Value::Empty => {}
            }
        }
    }
    let body = &text[crate::markdown::frontmatter_len(text)..];
    let ok = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '/');
    let mut prev = ' ';
    for (i, c) in body.char_indices() {
        if c == '#' && prev.is_whitespace() {
            let rest = &body[i + 1..];
            let end = rest.find(|c: char| !ok(c)).unwrap_or(rest.len());
            let tag = &rest[..end];
            if !tag.is_empty() && !tag.chars().all(|c| c.is_ascii_digit()) {
                push(tag);
            }
        }
        prev = c;
    }
    out
}

/// Does a note with `tags` match a `#tag` search for `want` (lower-case)?
/// Nested tags match their parents: `#work` finds `work/meetings`.
fn has_tag(tags: &[String], want: &str) -> bool {
    tags.iter()
        .any(|t| t == want || t.strip_prefix(want).is_some_and(|r| r.starts_with('/')))
}

/// Notes for the sidebar filter, best first. `#tag` (or `tag:name`) lists
/// notes with that tag. Other text lists notes whose name contains it,
/// then notes whose text contains it, then looser (fuzzy) name matches.
/// `contents` gives a note's text lower-cased, if loaded.
pub fn filter_notes<T: AsRef<str>>(
    root: &Path,
    notes: &[PathBuf],
    query: &str,
    mut contents: impl FnMut(&Path) -> Option<T>,
    limit: usize,
) -> Vec<PathBuf> {
    let q = query.trim();
    if let Some(tag) = q.strip_prefix('#').or_else(|| q.strip_prefix("tag:")) {
        let tag = tag.trim().to_lowercase();
        if tag.is_empty() {
            return Vec::new();
        }
        let mut out: Vec<PathBuf> = notes
            .iter()
            .filter(|p| contents(p).is_some_and(|t| has_tag(&note_tags(t.as_ref()), &tag)))
            .cloned()
            .collect();
        out.sort();
        out.truncate(limit);
        return out;
    }
    let lower = q.to_lowercase();
    let name_of = |p: &Path| {
        p.file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let mut exact: Vec<(i64, &PathBuf)> = Vec::new();
    let mut fuzzy: Vec<(i64, &PathBuf)> = Vec::new();
    for p in notes {
        let name = name_of(p);
        let rel = p.strip_prefix(root).unwrap_or(p).to_string_lossy().into_owned();
        let Some(score) = fuzzy_score(q, &name).map(|s| s + 1000).or_else(|| fuzzy_score(q, &rel)) else {
            continue;
        };
        if name.to_lowercase().contains(&lower) {
            exact.push((score, p));
        } else {
            fuzzy.push((score, p));
        }
    }
    let by_score = |a: &(i64, &PathBuf), b: &(i64, &PathBuf)| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1));
    exact.sort_by(by_score);
    fuzzy.sort_by(by_score);
    let mut out: Vec<PathBuf> = exact.into_iter().map(|(_, p)| p.clone()).collect();
    let mut seen: std::collections::HashSet<PathBuf> = out.iter().cloned().collect();
    if lower.chars().count() >= 2 {
        for p in notes {
            if out.len() >= limit {
                break;
            }
            if !seen.contains(p) && contents(p).is_some_and(|t| t.as_ref().contains(&lower)) {
                out.push(p.clone());
                seen.insert(p.clone());
            }
        }
    }
    for (_, p) in fuzzy {
        if out.len() >= limit {
            break;
        }
        if !seen.contains(p) {
            out.push(p.clone());
        }
    }
    out.truncate(limit);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_all_basics() {
        assert_eq!(find_all("a cat, a Cat", "cat", false), vec![(2, 5), (9, 12)]);
        assert_eq!(find_all("a cat, a Cat", "cat", true), vec![(2, 5)]);
        assert_eq!(find_all("aaaa", "aa", false), vec![(0, 2), (2, 4)]);
        assert!(find_all("abc", "", false).is_empty());
        assert!(find_all("ab", "abc", false).is_empty());
        // Offsets are in chars, not bytes.
        assert_eq!(find_all("é—Ünïcode ü", "ü", false), vec![(2, 3), (10, 11)]);
        // A char whose lowercase is several chars (İ) keeps offsets aligned.
        assert_eq!(find_all("İx x", "x", false), vec![(1, 2), (3, 4)]);
    }

    #[test]
    fn fuzzy_basics() {
        assert!(fuzzy_score("mtg", "Meeting notes").is_some());
        assert!(fuzzy_score("xyz", "Meeting notes").is_none());
        assert_eq!(fuzzy_score("", "anything"), Some(0));
        // Word start and prefix beat a scattered match.
        assert!(fuzzy_score("pl", "Plan").unwrap() > fuzzy_score("pl", "Apple").unwrap());
        // Consecutive beats scattered.
        assert!(
            fuzzy_score("note", "Notes").unwrap() > fuzzy_score("note", "No time to eat").unwrap()
        );
        // Case-insensitive, unicode.
        assert!(fuzzy_score("ÜB", "übersicht").is_some());
    }

    #[test]
    fn snippets() {
        assert_eq!(
            matching_line("one\nThe Quick fox\n", "quick"),
            Some("The Quick fox".into())
        );
        assert_eq!(matching_line("nothing here", "zzz"), None);
        let long = format!("{}needle{}", "a".repeat(100), "b".repeat(100));
        let s = matching_line(&long, "needle").unwrap();
        assert!(s.starts_with('…') && s.ends_with('…') && s.contains("needle"));
    }

    #[test]
    fn ranking() {
        let root = Path::new("/v");
        let notes: Vec<PathBuf> = [
            "/v/Plan.md",
            "/v/Projects/Apple.md",
            "/v/Journal/2026-12-08.md",
            "/v/Ideas.md",
        ]
        .map(PathBuf::from)
        .into();
        let hits = rank(root, &notes, "pl", |_| None, 10);
        assert_eq!(hits[0].path, PathBuf::from("/v/Plan.md"));
        // Folder part matches too.
        let hits = rank(root, &notes, "jour", |_| None, 10);
        assert_eq!(hits[0].path, PathBuf::from("/v/Journal/2026-12-08.md"));
        // Content matches come after name matches.
        let hits = rank(
            root,
            &notes,
            "sync",
            |p| (p.ends_with("Ideas.md")).then(|| "Use Nextcloud sync".into()),
            10,
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].snippet.as_deref(), Some("Use Nextcloud sync"));
    }

    #[test]
    fn note_tags_from_frontmatter_and_text() {
        let t = "---\ntags: [Phone, '#home']\n---\n# Heading\nSee #work/meetings and #2026 or a#b, #todo.\n";
        assert_eq!(note_tags(t), ["phone", "home", "work/meetings", "todo"]);
    }

    #[test]
    fn filter_by_name_content_and_tag() {
        use std::rc::Rc;
        let root = PathBuf::from("/v");
        let notes: Vec<PathBuf> = ["/v/GrapheneOS Switch Audit.md", "/v/Pixel notes.md", "/v/Pix Elm.md", "/v/Other.md"]
            .iter()
            .map(PathBuf::from)
            .collect();
        let text = |p: &Path| -> Option<Rc<str>> {
            Some(match p.file_stem()?.to_str()? {
                "GrapheneOS Switch Audit" => "---\ntags: [phone]\n---\naudit of my **pixel 8a**".into(),
                "Other" => "#work/meetings".into(),
                _ => "".into(),
            })
        };
        let names = |v: Vec<PathBuf>| -> Vec<String> {
            v.iter().map(|p| p.file_stem().unwrap().to_string_lossy().into_owned()).collect()
        };
        // Name contains it, then content, then fuzzy name.
        assert_eq!(
            names(filter_notes(&root, &notes, "Pixel", text, 10)),
            ["Pixel notes", "GrapheneOS Switch Audit", "Pix Elm"]
        );
        assert_eq!(names(filter_notes(&root, &notes, "#phone", text, 10)), ["GrapheneOS Switch Audit"]);
        assert_eq!(names(filter_notes(&root, &notes, "#work", text, 10)), ["Other"]);
        assert_eq!(names(filter_notes(&root, &notes, "tag:WORK/meetings", text, 10)), ["Other"]);
    }
}
