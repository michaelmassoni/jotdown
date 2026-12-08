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
}
