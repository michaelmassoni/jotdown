//! Links between notes: parsing a link's raw text, resolving it to a note,
//! and rewriting links when a note is renamed.
//!
//! Two kinds are supported:
//! - markdown links with a relative path: `[text](other.md)`,
//!   `[text](../dir/My%20note.md#heading)`, `[text](/from/vault/root.md)`;
//! - wikilinks: `[[Note]]`, `[[dir/Note]]`, `[[Note|shown text]]`,
//!   `[[Note#heading]]`, resolved the way Obsidian does: by file name,
//!   case-insensitive, preferring the linking note's folder, then the
//!   shortest path.

use std::ops::Range;
use std::path::{Component, Path, PathBuf};

use pulldown_cmark::{Event, LinkType, Options, Parser, Tag};

use crate::vault::is_note;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// Destination of a markdown link or autolink, as written.
    Url(String),
    /// Target of a wikilink (before any `|alias`), as written.
    Wiki(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// An existing note in the vault: open it in the app.
    Note(PathBuf),
    /// A wikilink to a note that doesn't exist yet: create it here.
    NewNote(PathBuf),
    /// A non-note file (PDF, image...): open with the default app.
    File(PathBuf),
    /// A URL with a scheme: open in the browser.
    External(String),
}

/// Parse the raw text of a link: `[text](url "title")`, `<url>` or
/// `[[target|alias]]`.
pub fn parse(raw: &str) -> Option<Link> {
    let raw = raw.trim();
    if let Some(inner) = raw.strip_prefix("[[").and_then(|s| s.strip_suffix("]]")) {
        let target = inner.split('|').next().unwrap_or("").trim();
        return (!target.is_empty()).then(|| Link::Wiki(target.to_string()));
    }
    let url = if let Some(inner) = raw.strip_prefix('<').and_then(|s| s.strip_suffix('>')) {
        inner
    } else {
        let open = raw.rfind("](")?;
        url_token(raw[open + 2..].strip_suffix(')')?)?.0
    };
    (!url.is_empty()).then(|| Link::Url(url.to_string()))
}

/// The URL inside `(...)` of an inline link: `<a b.md>` or `a%20b.md`,
/// optionally followed by a title. Returns it and its byte range in `s`.
fn url_token(s: &str) -> Option<(&str, Range<usize>)> {
    let lead = s.len() - s.trim_start().len();
    let rest = &s[lead..];
    if let Some(inner) = rest.strip_prefix('<') {
        let end = inner.find('>')?;
        return Some((&inner[..end], lead + 1..lead + 1 + end));
    }
    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    Some((&rest[..end], lead..lead + end))
}

/// True for URLs with a scheme (`https:`, `mailto:`, `file:`...).
pub fn is_external(url: &str) -> bool {
    match url.find(':') {
        // Length > 1 so a Windows drive letter (`C:`) isn't a scheme.
        Some(i) if i > 1 => url[..i]
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')),
        _ => url.starts_with("//"),
    }
}

/// Resolve `link` written in note `from`. `notes` is every note in the
/// vault. `None` for links to a heading in the same note, or to a
/// relative path that doesn't exist.
pub fn resolve(link: &Link, from: &Path, vault: &Path, notes: &[PathBuf]) -> Option<Target> {
    match link {
        Link::Url(url) if is_external(url) => Some(Target::External(url.clone())),
        Link::Url(url) => {
            let p = relative_target(url, from, vault)?;
            if notes.contains(&p) {
                return Some(Target::Note(p));
            }
            // `[x](Other)`: Obsidian-style markdown links without `.md`.
            let with_md = append_md(&p);
            if !is_note(&p) && notes.contains(&with_md) {
                return Some(Target::Note(with_md));
            }
            p.is_file().then_some(Target::File(p))
        }
        Link::Wiki(target) => {
            let name = wiki_name(target);
            if name.is_empty() {
                return None;
            }
            if let Some(p) = find_wiki(name, from, vault, notes) {
                return Some(Target::Note(p));
            }
            let rel = append_md(Path::new(name));
            let base = if name.contains('/') {
                vault.to_path_buf()
            } else {
                from.parent().unwrap_or(vault).to_path_buf()
            };
            Some(Target::NewNote(base.join(rel)))
        }
    }
}

fn append_md(p: &Path) -> PathBuf {
    if is_note(p) {
        return p.to_path_buf();
    }
    let mut s = p.as_os_str().to_owned();
    s.push(".md");
    PathBuf::from(s)
}

/// The note part of a wikilink target (before `#heading` / `^block`).
fn wiki_name(target: &str) -> &str {
    target.split(['#', '^']).next().unwrap_or("").trim()
}

/// The file a relative markdown link points at (it need not exist):
/// fragment dropped, `%XX` decoded, `/` meaning the vault root.
fn relative_target(url: &str, from: &Path, vault: &Path) -> Option<PathBuf> {
    let path = url.split(['#', '?']).next().unwrap_or("");
    if path.is_empty() {
        return None;
    }
    let path = percent_decode(path);
    let joined = match path.strip_prefix('/') {
        Some(rest) => vault.join(rest),
        None => from.parent()?.join(&path),
    };
    Some(normalize(&joined))
}

/// Resolve `.` and `..` without touching the filesystem.
fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2]))
        {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Spaces and characters that would end the link are percent-encoded.
fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            ' ' => out.push_str("%20"),
            '(' => out.push_str("%28"),
            ')' => out.push_str("%29"),
            '<' => out.push_str("%3C"),
            '>' => out.push_str("%3E"),
            '%' => out.push_str("%25"),
            c => out.push(c),
        }
    }
    out
}

/// Vault-relative path without `.md`, with `/` separators.
fn rel_name(vault: &Path, note: &Path) -> String {
    let rel = note.strip_prefix(vault).unwrap_or(note);
    let s = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/");
    match s.len().checked_sub(3) {
        Some(n) if s[n..].eq_ignore_ascii_case(".md") => s[..n].to_string(),
        _ => s,
    }
}

/// The note a wikilink name refers to, if any (see the module docs).
pub fn find_wiki(name: &str, from: &Path, vault: &Path, notes: &[PathBuf]) -> Option<PathBuf> {
    let key = name.trim().trim_end_matches(".md").to_lowercase();
    if key.is_empty() {
        return None;
    }
    let here = from.parent();
    notes
        .iter()
        .filter(|n| {
            let rel = rel_name(vault, n).to_lowercase();
            if key.contains('/') {
                rel == key || rel.ends_with(&format!("/{key}"))
            } else {
                rel.rsplit('/').next() == Some(key.as_str())
            }
        })
        .min_by_key(|n| (n.parent() != here, n.components().count(), n.as_path()))
        .cloned()
}

/// Every link (and inline image) in `text` that a reader could follow, with the byte range of
/// the part naming the target: the wikilink name or the URL path.
fn targets(text: &str) -> Vec<(Link, Range<usize>)> {
    let opts = Options::ENABLE_WIKILINKS | Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH;
    let mut out = Vec::new();
    for (ev, r) in Parser::new_ext(text, opts).into_offset_iter() {
        let link_type = match ev {
            Event::Start(Tag::Link { link_type, .. }) => link_type,
            // Images too (`![](a.png)`), so moved attachments are followed.
            Event::Start(Tag::Image { link_type: LinkType::Inline, .. }) => LinkType::Inline,
            _ => continue,
        };
        let raw = &text[r.clone()];
        match link_type {
            LinkType::WikiLink { .. } => {
                let Some(inner) = raw.strip_prefix("[[").and_then(|s| s.strip_suffix("]]")) else {
                    continue;
                };
                let target = inner.split('|').next().unwrap_or("");
                let name = wiki_name(target);
                let lead = target.len() - target.trim_start().len();
                let start = r.start + 2 + lead;
                out.push((Link::Wiki(name.to_string()), start..start + name.len()));
            }
            LinkType::Inline => {
                let Some(open) = raw.rfind("](") else { continue };
                let Some(body) = raw[open + 2..].strip_suffix(')') else {
                    continue;
                };
                let Some((url, ur)) = url_token(body) else { continue };
                let path_len = url.find(['#', '?']).unwrap_or(url.len());
                if path_len == 0 || is_external(url) {
                    continue;
                }
                let start = r.start + open + 2 + ur.start;
                out.push((Link::Url(url.to_string()), start..start + path_len));
            }
            _ => {}
        }
    }
    out
}

/// Path from directory `from_dir` to `to`, with `..` as needed.
fn relative_path(from_dir: &Path, to: &Path) -> String {
    let a: Vec<_> = from_dir.components().collect();
    let b: Vec<_> = to.components().collect();
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut parts: Vec<String> = vec!["..".into(); a.len() - common];
    parts.extend(b[common..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned()));
    parts.join("/")
}

/// Where `p` is after the renames or moves in `moves` (each `(old, new)` a
/// note, file or folder), or `None` if none of them touched it.
pub fn moved_path(p: &Path, moves: &[(PathBuf, PathBuf)]) -> Option<PathBuf> {
    moves.iter().find_map(|(old, new)| {
        let rest = p.strip_prefix(old).ok()?;
        Some(if rest.as_os_str().is_empty() { new.clone() } else { new.join(rest) })
    })
}

/// Rewrite the links in `text` after the renames or moves in `moves`
/// (each `(old, new)` a note or a folder): links to anything that moved now
/// lead to its new place, and if the note itself moved from `note_old` to
/// `note_new` (another folder), its relative links still lead to the same
/// files. `notes` is the vault's notes as they were before the moves (so
/// wikilinks resolve as they did). Wikilinks by bare name stay as they are
/// unless the file name changed. Returns the new text and the number of
/// links changed, or `None` if nothing changed.
pub fn rewrite_for_moves(
    text: &str,
    note_old: &Path,
    note_new: &Path,
    vault: &Path,
    notes: &[PathBuf],
    moves: &[(PathBuf, PathBuf)],
) -> Option<(String, usize)> {
    let same_dir = note_old.parent() == note_new.parent();
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    for (link, range) in targets(text) {
        let current = &text[range.clone()];
        match &link {
            Link::Wiki(name) => {
                let Some(old) = find_wiki(name, note_old, vault, notes) else { continue };
                let Some(new) = moved_path(&old, moves) else { continue };
                let style = |p: &Path| {
                    let rel = rel_name(vault, p);
                    if name.contains('/') {
                        rel
                    } else {
                        rel.rsplit('/').next().unwrap_or("").to_string()
                    }
                };
                let to = style(&new);
                if to != style(&old) && to != current {
                    edits.push((range, to));
                }
            }
            Link::Url(url) => {
                let Some(p) = relative_target(url, note_old, vault) else { continue };
                // `[x](Plan)` may mean Plan.md.
                let (target, appended) =
                    if moved_path(&p, moves).is_none() && !is_note(&p) && moved_path(&append_md(&p), moves).is_some() {
                        (append_md(&p), true)
                    } else {
                        (p, false)
                    };
                let moved = moved_path(&target, moves);
                let rooted = url.starts_with('/');
                if moved.is_none() && (same_dir || rooted) {
                    continue;
                }
                let dest = moved.unwrap_or(target);
                let mut to = if rooted {
                    format!("/{}", relative_path(vault, &dest))
                } else {
                    relative_path(note_new.parent().unwrap_or(vault), &dest)
                };
                if appended && to.len() >= 3 && to[to.len() - 3..].eq_ignore_ascii_case(".md") {
                    to.truncate(to.len() - 3);
                }
                // `<a b.md>` keeps its spaces; bare URLs need them encoded.
                let angle = text[..range.start].ends_with('<');
                let to = if angle { to } else { percent_encode(&to) };
                if to != current {
                    edits.push((range, to));
                }
            }
        }
    }
    if edits.is_empty() {
        return None;
    }
    let n = edits.len();
    let mut out = text.to_string();
    for (r, s) in edits.into_iter().rev() {
        out.replace_range(r, &s);
    }
    Some((out, n))
}

/// Note names for `[[` suggestions: every note's file name without `.md`,
/// ranked by `crate::search::fuzzy_score` against `query`, best first.
/// Each entry is (name to insert, vault-relative path for display).
pub fn suggest(query: &str, vault: &Path, notes: &[PathBuf], limit: usize) -> Vec<(String, String)> {
    let mut scored: Vec<(i64, String, String)> = notes
        .iter()
        .filter_map(|n| {
            let rel = rel_name(vault, n);
            let name = rel.rsplit('/').next().unwrap_or("").to_string();
            let score = crate::search::fuzzy_score(query, &name)?;
            Some((score, name, rel))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.2.len().cmp(&b.2.len())).then_with(|| a.2.cmp(&b.2)));
    scored.truncate(limit);
    scored.into_iter().map(|(_, n, r)| (n, r)).collect()
}

// ---------------------------------------------------------------- images ----

const IMAGE_EXTS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "avif", "tif", "tiff", "ico",
];

pub fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| IMAGE_EXTS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// The image on a line that holds only an image: `![alt](src "title")` or
/// Obsidian's `![[file.png]]` / `![[file.png|300]]`.
pub fn image_line(line: &str) -> Option<Link> {
    let t = line.trim();
    if let Some(inner) = t.strip_prefix("![[").and_then(|s| s.strip_suffix("]]")) {
        if inner.contains("]]") || inner.contains("[[") {
            return None;
        }
        let name = inner.split('|').next().unwrap_or("").trim();
        return (!name.is_empty()).then(|| Link::Wiki(name.to_string()));
    }
    let rest = t.strip_prefix("![")?.strip_suffix(')')?;
    let mid = rest.find("](")?;
    if rest[mid + 2..].contains("](") {
        return None; // more than one image or link on the line
    }
    let (url, _) = url_token(&rest[mid + 2..])?;
    (!url.is_empty()).then(|| Link::Url(url.to_string()))
}

/// The image file an image line points at, if it exists. Markdown paths
/// are relative to the note (or the vault with a leading `/`); `![[name]]`
/// is looked up next to the note, in the attachments folder, at the vault
/// root, then anywhere in the vault.
pub fn resolve_image(link: &Link, from: &Path, vault: &Path) -> Option<PathBuf> {
    match link {
        Link::Url(url) => {
            if is_external(url) {
                return None;
            }
            relative_target(url, from, vault).filter(|p| p.is_file())
        }
        Link::Wiki(name) => {
            let rel = Path::new(name);
            let dirs = [
                from.parent().map(Path::to_path_buf),
                Some(attachment_dir(vault, from)),
                Some(vault.to_path_buf()),
            ];
            if let Some(p) = dirs.into_iter().flatten().map(|d| d.join(rel)).find(|p| p.is_file()) {
                return Some(p);
            }
            find_file(vault, name)
        }
    }
}

/// A file anywhere under `root` (hidden folders skipped) whose vault path
/// ends with `name`, compared case-insensitively.
fn find_file(root: &Path, name: &str) -> Option<PathBuf> {
    let want = name.trim_start_matches('/').to_lowercase();
    let file = want.rsplit('/').next()?.to_string();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if crate::vault::is_hidden(&p) {
                continue;
            }
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                stack.push(p);
            } else if e.file_name().to_string_lossy().to_lowercase() == file {
                let rel = p.strip_prefix(root).map(|r| r.to_string_lossy().to_lowercase());
                if rel.is_ok_and(|r| r.replace('\\', "/").ends_with(&want)) {
                    return Some(p);
                }
            }
        }
    }
    None
}

/// Where pasted and dropped images go for `note`: the Obsidian setting in
/// `.obsidian/app.json` (`attachmentFolderPath`) if there is one, else
/// `<vault>/Attachments` (or an existing `attachments`).
pub fn attachment_dir(vault: &Path, note: &Path) -> PathBuf {
    attachment_dir_with(vault, note, None)
}

/// `attachment_dir`, unless Jotdown's own setting (a folder in the vault,
/// same forms as Obsidian's) is given.
pub fn attachment_dir_with(vault: &Path, note: &Path, own: Option<&str>) -> PathBuf {
    let setting = own.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).or_else(|| {
        std::fs::read_to_string(vault.join(".obsidian/app.json"))
            .ok()
            .and_then(|json| json_string(&json, "attachmentFolderPath"))
    });
    let here = note.parent().unwrap_or(vault);
    match setting.as_deref() {
        // An existing lower-case folder wins (older Jotdown folders).
        // By listed name: on case-insensitive storage (Android) `is_dir` would also
        // match "Attachments" and links would get the wrong case for Linux.
        None if has_dir_named(vault, "attachments") => vault.join("attachments"),
        None => vault.join("Attachments"),
        Some("" | "/") => vault.to_path_buf(),
        Some(s) if s == "." || s.starts_with("./") => normalize(&here.join(s)),
        Some(s) => normalize(&vault.join(s.trim_start_matches('/'))),
    }
}

/// Whether `parent` has a folder named exactly `name` (case-sensitive, even
/// where the file system isn't).
fn has_dir_named(parent: &Path, name: &str) -> bool {
    std::fs::read_dir(parent)
        .map(|rd| rd.flatten().any(|e| e.file_name() == name && e.path().is_dir()))
        .unwrap_or(false)
}

/// A top-level string value from simple JSON (no escapes beyond `\"`).
pub(crate) fn json_string(json: &str, key: &str) -> Option<String> {
    let at = json.find(&format!("\"{key}\""))?;
    let rest = json[at + key.len() + 2..].trim_start().strip_prefix(':')?.trim_start();
    let body = rest.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => out.push(chars.next()?),
            c => out.push(c),
        }
    }
    None
}

/// Markdown that embeds `image` in `note`: `![](relative%20path.png)`.
pub fn image_markdown(note: &Path, image: &Path) -> String {
    let dir = note.parent().unwrap_or(Path::new(""));
    format!("![]({})", percent_encode(&relative_path(dir, image)))
}

/// `dir/name`, or `dir/stem 1.ext`, `dir/stem 2.ext`... if it exists.
pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    if !p.exists() {
        return p;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) => (s, format!(".{e}")),
        None => (name, String::new()),
    };
    (1..)
        .map(|i| dir.join(format!("{stem} {i}{ext}")))
        .find(|p| !p.exists())
        .expect("some name is free")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    fn vault() -> (PathBuf, Vec<PathBuf>) {
        let notes = [
            "/v/Home.md",
            "/v/Ideas.md",
            "/v/work/Ideas.md",
            "/v/work/Plan 2027.md",
            "/v/work/deep/Notes.md",
        ];
        (p("/v"), notes.iter().map(|s| p(s)).collect())
    }

    #[test]
    fn parse_links() {
        assert_eq!(parse("[a](b.md)"), Some(Link::Url("b.md".into())));
        assert_eq!(parse("[a](<b c.md> \"t\")"), Some(Link::Url("b c.md".into())));
        assert_eq!(parse("<https://x.org>"), Some(Link::Url("https://x.org".into())));
        assert_eq!(parse("[[Note|shown]]"), Some(Link::Wiki("Note".into())));
        assert_eq!(parse("[[ Note#h ]]"), Some(Link::Wiki("Note#h".into())));
        assert_eq!(parse("[[]]"), None);
        assert_eq!(parse("plain"), None);
    }

    #[test]
    fn external_urls() {
        assert!(is_external("https://x.org"));
        assert!(is_external("mailto:a@b.c"));
        assert!(!is_external("notes/a.md"));
        assert!(!is_external("C:/x.md"));
        assert!(!is_external("a.md#x:y"));
    }

    #[test]
    fn resolve_markdown_links() {
        let (v, notes) = vault();
        let from = p("/v/work/Plan 2027.md");
        let r = |u: &str| resolve(&Link::Url(u.into()), &from, &v, &notes);
        assert_eq!(r("Ideas.md"), Some(Target::Note(p("/v/work/Ideas.md"))));
        assert_eq!(r("../Ideas.md#top"), Some(Target::Note(p("/v/Ideas.md"))));
        assert_eq!(r("/Home.md"), Some(Target::Note(p("/v/Home.md"))));
        assert_eq!(r("deep/Notes"), Some(Target::Note(p("/v/work/deep/Notes.md"))));
        assert_eq!(r("Plan%202027.md"), Some(Target::Note(p("/v/work/Plan 2027.md"))));
        assert_eq!(r("#heading"), None);
        assert_eq!(r("missing.md"), None);
        assert_eq!(r("https://x.org"), Some(Target::External("https://x.org".into())));
    }

    #[test]
    fn resolve_wikilinks() {
        let (v, notes) = vault();
        let r = |from: &str, t: &str| resolve(&Link::Wiki(t.into()), &p(from), &v, &notes);
        // Same folder wins, then the shortest path.
        assert_eq!(r("/v/work/Plan 2027.md", "ideas"), Some(Target::Note(p("/v/work/Ideas.md"))));
        assert_eq!(r("/v/Home.md", "Ideas"), Some(Target::Note(p("/v/Ideas.md"))));
        assert_eq!(r("/v/work/deep/Notes.md", "Ideas"), Some(Target::Note(p("/v/Ideas.md"))));
        assert_eq!(r("/v/Home.md", "work/Ideas#x"), Some(Target::Note(p("/v/work/Ideas.md"))));
        assert_eq!(r("/v/Home.md", "Notes.md"), Some(Target::Note(p("/v/work/deep/Notes.md"))));
        assert_eq!(r("/v/work/Ideas.md", "New one"), Some(Target::NewNote(p("/v/work/New one.md"))));
        assert_eq!(r("/v/work/Ideas.md", "a/B"), Some(Target::NewNote(p("/v/a/B.md"))));
        assert_eq!(r("/v/Home.md", "#heading"), None);
    }

    fn rewrite_for_rename(text: &str, note: &Path, v: &Path, notes: &[PathBuf], old: &Path, new: &Path) -> Option<(String, usize)> {
        rewrite_for_moves(text, note, note, v, notes, &[(old.to_path_buf(), new.to_path_buf())])
    }

    fn rebase_links(text: &str, old: &Path, new: &Path, v: &Path) -> Option<(String, usize)> {
        rewrite_for_moves(text, old, new, v, &[], &[(old.to_path_buf(), new.to_path_buf())])
    }

    #[test]
    fn rename_rewrites_links() {
        let (v, notes) = vault();
        let text = "See [[Plan 2027]], [[plan 2027|the plan]], [[work/Plan 2027#Goals]],\n\
                    [p](Plan%202027.md#x), [q](<Plan 2027.md>), [r](/work/Plan%202027.md),\n\
                    [[Ideas]], [s](Ideas.md), `[[Plan 2027]]` and https://x.org.\n";
        let (out, n) = rewrite_for_rename(
            text,
            &p("/v/work/Ideas.md"),
            &v,
            &notes,
            &p("/v/work/Plan 2027.md"),
            &p("/v/work/Roadmap (final).md"),
        )
        .unwrap();
        assert_eq!(n, 6);
        assert_eq!(
            out,
            "See [[Roadmap (final)]], [[Roadmap (final)|the plan]], [[work/Roadmap (final)#Goals]],\n\
             [p](Roadmap%20%28final%29.md#x), [q](<Roadmap (final).md>), [r](/work/Roadmap%20%28final%29.md),\n\
             [[Ideas]], [s](Ideas.md), `[[Plan 2027]]` and https://x.org.\n"
        );
        // From another folder: relative paths are rebuilt.
        let (out, _) = rewrite_for_rename(
            "[a](work/Plan%202027.md) [b](work/Plan%202027)",
            &p("/v/Home.md"),
            &v,
            &notes,
            &p("/v/work/Plan 2027.md"),
            &p("/v/work/Plan.md"),
        )
        .unwrap();
        assert_eq!(out, "[a](work/Plan.md) [b](work/Plan)");
        assert!(rewrite_for_rename("[[Home]]", &p("/v/Ideas.md"), &v, &notes, &p("/v/x.md"), &p("/v/y.md")).is_none());
    }

    #[test]
    fn moved_note_keeps_its_links() {
        let v = p("/v");
        let text = "[a](Ideas.md#x) [b](../Home.md) [c](/Home.md) [[Plan]] [d](deep/My%20Note.md) [e](https://x.org)";
        let (out, n) =
            rebase_links(text, &p("/v/work/Plan.md"), &p("/v/archive/2026/Plan.md"), &v).unwrap();
        assert_eq!(n, 3);
        assert_eq!(
            out,
            "[a](../../work/Ideas.md#x) [b](../../Home.md) [c](/Home.md) [[Plan]] [d](../../work/deep/My%20Note.md) [e](https://x.org)"
        );
        assert!(rebase_links(text, &p("/v/work/Plan.md"), &p("/v/work/Renamed.md"), &v).is_none());
    }


    #[test]
    fn folder_move_rewrites_links() {
        let (v, notes) = vault();
        let moves = [(p("/v/work"), p("/v/archive/job"))];
        // From outside: paths into the folder change; bare wikilinks don't.
        let text = "[a](work/Plan%202027.md) [b](work/deep/Notes) [[Plan 2027]] [[work/Ideas]] [c](/work/Ideas.md) [d](Ideas.md)";
        let (out, n) = rewrite_for_moves(text, &p("/v/Home.md"), &p("/v/Home.md"), &v, &notes, &moves).unwrap();
        assert_eq!(n, 4);
        assert_eq!(
            out,
            "[a](archive/job/Plan%202027.md) [b](archive/job/deep/Notes) [[Plan 2027]] [[archive/job/Ideas]] [c](/archive/job/Ideas.md) [d](Ideas.md)"
        );
        // Inside the folder: links within it stay; links out are rebased.
        let text = "[a](Ideas.md) [b](deep/Notes.md) [c](../Home.md) [[Home]]";
        let (out, n) = rewrite_for_moves(
            text,
            &p("/v/work/Plan 2027.md"),
            &p("/v/archive/job/Plan 2027.md"),
            &v,
            &notes,
            &moves,
        )
        .unwrap();
        assert_eq!(n, 1);
        assert_eq!(out, "[a](Ideas.md) [b](deep/Notes.md) [c](../../Home.md) [[Home]]");
        // Renaming the folder in place.
        let moves = [(p("/v/work"), p("/v/Work 2026"))];
        let (out, _) =
            rewrite_for_moves("[x](work/Ideas.md)", &p("/v/Home.md"), &p("/v/Home.md"), &v, &notes, &moves).unwrap();
        assert_eq!(out, "[x](Work%202026/Ideas.md)");
        assert!(rewrite_for_moves("[[Ideas]] [y](Home.md)", &p("/v/Ideas.md"), &p("/v/Ideas.md"), &v, &notes, &moves).is_none());
    }
    #[test]
    fn suggestions() {
        let (v, notes) = vault();
        let s = suggest("ide", &v, &notes, 10);
        assert_eq!(s[0], ("Ideas".to_string(), "Ideas".to_string()));
        assert_eq!(s[1], ("Ideas".to_string(), "work/Ideas".to_string()));
        assert_eq!(suggest("", &v, &notes, 2).len(), 2);
    }

    #[test]
    fn image_lines() {
        assert_eq!(image_line("![a cat](cat.png)"), Some(Link::Url("cat.png".into())));
        assert_eq!(image_line("  ![](<my cat.png> \"t\") "), Some(Link::Url("my cat.png".into())));
        assert_eq!(image_line("![[cat.png|300]]"), Some(Link::Wiki("cat.png".into())));
        assert_eq!(image_line("![a](x.png) ![b](y.png)"), None);
        assert_eq!(image_line("text ![a](x.png)"), None);
        assert_eq!(image_line("[a](x.png)"), None);
        assert!(is_image(Path::new("a/B.JPG")));
        assert!(!is_image(Path::new("a.md")));
    }

    #[test]
    fn image_files() {
        let root = std::env::temp_dir().join(format!("jotdown-img-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("notes")).unwrap();
        std::fs::create_dir_all(root.join("media/2024")).unwrap();
        std::fs::create_dir_all(root.join("attachments")).unwrap();
        std::fs::write(root.join("notes/local.png"), "x").unwrap();
        std::fs::write(root.join("media/2024/Deep.png"), "x").unwrap();
        std::fs::write(root.join("attachments/a b.png"), "x").unwrap();
        let note = root.join("notes/n.md");
        let r = |l: Link| resolve_image(&l, &note, &root);
        assert_eq!(r(Link::Url("local.png".into())), Some(root.join("notes/local.png")));
        assert_eq!(r(Link::Url("../attachments/a%20b.png".into())), Some(root.join("attachments/a b.png")));
        assert_eq!(r(Link::Url("missing.png".into())), None);
        assert_eq!(r(Link::Url("https://x.org/a.png".into())), None);
        assert_eq!(r(Link::Wiki("a b.png".into())), Some(root.join("attachments/a b.png")));
        assert_eq!(r(Link::Wiki("deep.png".into())), Some(root.join("media/2024/Deep.png")));
        assert_eq!(r(Link::Wiki("2024/Deep.png".into())), Some(root.join("media/2024/Deep.png")));
        assert_eq!(r(Link::Wiki("nope.png".into())), None);

        // Attachment folder: default, then Obsidian's setting.
        assert_eq!(attachment_dir(&root, &note), root.join("attachments"));
        std::fs::create_dir_all(root.join(".obsidian")).unwrap();
        let set = |v: &str| {
            std::fs::write(root.join(".obsidian/app.json"), format!("{{\n  \"attachmentFolderPath\": \"{v}\"\n}}")).unwrap()
        };
        set("Files/img");
        assert_eq!(attachment_dir(&root, &note), root.join("Files/img"));
        set("./assets");
        assert_eq!(attachment_dir(&root, &note), root.join("notes/assets"));
        set("/");
        assert_eq!(attachment_dir(&root, &note), root);
        assert_eq!(attachment_dir_with(&root, &note, Some("media/img")), root.join("media/img"));
        assert_eq!(attachment_dir_with(&root, &note, Some(" ")), root, "blank = default");

        assert_eq!(unique_path(&root.join("notes"), "local.png"), root.join("notes/local 1.png"));
        assert_eq!(unique_path(&root.join("notes"), "new.png"), root.join("notes/new.png"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn image_markdown_is_relative() {
        assert_eq!(
            image_markdown(Path::new("/v/notes/n.md"), Path::new("/v/attachments/Pasted image 1.png")),
            "![](../attachments/Pasted%20image%201.png)"
        );
    }
}
