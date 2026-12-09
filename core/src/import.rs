//! First-launch setup and importing: what kind of notes folder a directory
//! is, the Obsidian settings worth carrying over, and creating a new
//! Jotdown folder.

use std::io;
use std::path::{Path, PathBuf};

use crate::links::json_string;
use crate::vault;

mod logseq;

/// Where a folder of notes came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Obsidian,
    SilverBullet,
    Logseq,
    Notion,
    Joplin,
    Bear,
    /// Plain markdown files.
    Markdown,
    /// Nothing in it yet.
    Empty,
    /// Files, but no notes.
    NoNotes,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Source::Obsidian => "Obsidian vault",
            Source::SilverBullet => "SilverBullet space",
            Source::Logseq => "Logseq graph",
            Source::Notion => "Notion export",
            Source::Joplin => "Joplin export",
            Source::Bear => "Bear export",
            Source::Markdown => "Markdown folder",
            Source::Empty => "Empty folder",
            Source::NoNotes => "Folder without notes",
        }
    }

    /// Opened as it is (true), or copied and converted into a new folder.
    pub fn opens_in_place(self) -> bool {
        !matches!(self, Source::Logseq | Source::Notion | Source::Joplin | Source::Bear)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detected {
    pub source: Source,
    pub notes: usize,
}

/// ` 0123456789abcdef0123456789abcdef` at the end of a Notion export name.
fn has_notion_id(stem: &str) -> bool {
    let Some((_, id)) = stem.rsplit_once(' ') else { return false };
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// What kind of notes folder `dir` is.
pub fn detect(dir: &Path) -> Detected {
    let notes = vault::all_notes(dir);
    let n = notes.len();
    let has = |p: &str| dir.join(p).exists();
    let source = if has(".obsidian") {
        Source::Obsidian
    } else if has("logseq/config.edn") && has("pages") {
        Source::Logseq
    } else if has("CONFIG.md") || has("SETTINGS.md") || has("_plug") {
        Source::SilverBullet
    } else if has("_resources") {
        Source::Joplin
    } else if n > 0
        && notes
            .iter()
            .filter(|p| p.file_stem().is_some_and(|s| has_notion_id(&s.to_string_lossy())))
            .count()
            * 2
            > n
    {
        Source::Notion
    } else if n > 0 {
        Source::Markdown
    } else if std::fs::read_dir(dir).is_ok_and(|mut d| d.next().is_none()) {
        Source::Empty
    } else {
        Source::NoNotes
    };
    Detected { source, notes: n }
}

/// Obsidian settings Jotdown can follow.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ObsidianSettings {
    /// Where new notes go: `root`, `current` or `folder` (Jotdown's
    /// `new_notes` uses the same values).
    pub new_notes: Option<String>,
    pub new_notes_folder: Option<String>,
    /// Read live by Jotdown already; shown in the summary.
    pub attachments: Option<String>,
    /// Daily notes and templates folders (for later features).
    pub daily_folder: Option<String>,
    pub templates_folder: Option<String>,
}

/// A top-level folder of `vault` whose name, ignoring a numbering prefix like
/// `4. ` and case, is one of `names` (e.g. `4. Assets` for `assets`).
pub fn guess_folder(vault: &Path, names: &[&str]) -> Option<String> {
    // Earlier names win, then the folder name.
    std::fs::read_dir(vault)
        .ok()?
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.'))
        .filter_map(|n| {
            let bare = n.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | '-' | '_' | ' ' | ')'));
            let rank = names.iter().position(|w| bare.eq_ignore_ascii_case(w))?;
            Some((rank, n))
        })
        .min()
        .map(|(_, n)| n)
}

/// Read `.obsidian/app.json`, `daily-notes.json` and `templates.json`;
/// folders they don't name are guessed from the vault's folder names.
pub fn obsidian_settings(vault: &Path) -> ObsidianSettings {
    let read = |f: &str| std::fs::read_to_string(vault.join(".obsidian").join(f)).ok();
    let nonempty = |s: Option<String>| s.filter(|s| !s.trim().is_empty());
    let app = read("app.json").unwrap_or_default();
    let new_notes = json_string(&app, "newFileLocation").filter(|v| matches!(v.as_str(), "root" | "current" | "folder"));
    ObsidianSettings {
        new_notes_folder: nonempty(json_string(&app, "newFileFolderPath")),
        new_notes,
        attachments: nonempty(json_string(&app, "attachmentFolderPath"))
            .or_else(|| guess_folder(vault, &["assets", "attachments", "attachment", "media", "images", "files"])),
        daily_folder: nonempty(read("daily-notes.json").and_then(|j| json_string(&j, "folder")))
            .or_else(|| guess_folder(vault, &["daily", "daily notes", "journal", "journals"])),
        templates_folder: nonempty(read("templates.json").and_then(|j| json_string(&j, "folder")))
            .or_else(|| guess_folder(vault, &["templates", "template"])),
    }
}

/// The note a new Jotdown folder starts with.
pub const WELCOME: &str = "\
---
tags: [jotdown]
---
# Welcome to Jotdown

Jotdown edits a plain folder of markdown files. Sync it with Nextcloud, OpenCloud, Syncthing or
anything else; every note stays a normal `.md` file.

## Writing

- **Bold**, *italic*, `code` and [links](https://example.org): the markup hides when the cursor
  leaves the line.
- Type `/` for headings, lists, tasks, tables, dividers and today's date.
- Select text for the formatting bar.

## Tasks

- [ ] Click a box to tick it, or press **Ctrl+Enter** on its line.
- [x] Done tasks stay in the text as `- [x]`.

## Links and tags

Link notes with `[[Note name]]` (type `[[` for suggestions) and **Ctrl+click** to follow;
**Alt+Left** goes back. Tags go in the frontmatter above or inline like #ideas. Click a tag to
find every note with it.

## Tables

| Shortcut | What it does |
| --- | --- |
| Ctrl+N | New note |
| Ctrl+P | Quick open |
| Ctrl+Shift+F | Filter notes |
| Ctrl+F | Find in note |

Delete this note whenever you like.
";

/// Starter folders made by `new_folder`.
pub const STARTER_FOLDERS: &[&str] = &["Attachments", "Daily", "Templates"];

/// Create a new notes folder `parent/name` (it may exist if empty), with
/// the welcome note and starter folders if asked. Returns its path.
pub fn new_folder(parent: &Path, name: &str, welcome: bool, starters: bool) -> io::Result<PathBuf> {
    let name = name.trim();
    if name.is_empty() || name.contains(['/', '\\']) || name.starts_with('.') {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "that isn't a usable folder name"));
    }
    let dir = parent.join(name);
    if dir.exists() && std::fs::read_dir(&dir)?.next().is_some() {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, "a folder with that name already has files in it"));
    }
    std::fs::create_dir_all(&dir)?;
    if starters {
        for f in STARTER_FOLDERS {
            std::fs::create_dir_all(dir.join(f))?;
        }
    }
    if welcome {
        vault::write_atomic(dir.join("Welcome.md"), WELCOME)?;
    }
    Ok(dir)
}


// ---------------------------------------------------------- converting ----
//
// Exports from other apps are copied into a new folder with their names
// tidied and their links fixed; the source is never written to.

/// What a conversion did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub notes: usize,
    /// Other files copied (images, PDFs, CSVs...).
    pub files: usize,
    /// Links rewritten to follow renamed files.
    pub links: usize,
    pub warnings: Vec<String>,
}

/// Every file under `dir` (relative paths, sorted), skipping hidden ones.
fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if vault::is_hidden(&p) {
                continue;
            }
            if p.is_dir() {
                stack.push(p);
            } else if let Ok(rel) = p.strip_prefix(dir) {
                out.push(rel.to_path_buf());
            }
        }
    }
    out.sort();
    out
}

/// `name` without a Notion page ID (` <32 hex>` before any extension).
fn strip_notion_id(name: &str) -> String {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && !e.contains(' ') => (s, Some(e)),
        _ => (name, None),
    };
    let stem = if has_notion_id(stem) { stem.rsplit_once(' ').map_or(stem, |(s, _)| s) } else { stem };
    match ext {
        Some(e) => format!("{stem}.{e}"),
        None => stem.to_string(),
    }
}

/// Bear's multi-word tags `#two words#` become `#two-words`.
fn bear_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev = ' ';
    for line in text.split_inclusive('\n') {
        let mut rest = line;
        while let Some(at) = rest.find('#') {
            let before = &rest[..at];
            let p = before.chars().last().unwrap_or(prev);
            out.push_str(before);
            let after = &rest[at + 1..];
            // `#a b#`: a closing '#' on the same line, words between, no
            // leading space, followed by whitespace or the end.
            let close = after.find('#').filter(|&c| {
                let inner = &after[..c];
                p.is_whitespace()
                    && !inner.is_empty()
                    && !inner.starts_with(' ')
                    && !inner.ends_with(' ')
                    && inner.contains(' ')
                    && !inner.contains(['\n', '[', ']', '(', ')'])
                    && after[c + 1..].chars().next().is_none_or(char::is_whitespace)
            });
            match close {
                Some(c) => {
                    out.push('#');
                    out.push_str(&after[..c].split_whitespace().collect::<Vec<_>>().join("-"));
                    rest = &after[c + 1..];
                }
                None => {
                    out.push('#');
                    rest = after;
                }
            }
            prev = '#';
        }
        out.push_str(rest);
        prev = line.chars().last().unwrap_or(prev);
    }
    out
}

/// New relative path for `rel` (a file in a `source` export).
fn converted_path(source: Source, rel: &Path) -> Option<PathBuf> {
    if source == Source::Logseq {
        return logseq::path(rel);
    }
    let mut out = PathBuf::new();
    for (i, c) in rel.components().enumerate() {
        let name = c.as_os_str().to_string_lossy();
        let name = match source {
            Source::Notion => strip_notion_id(&name),
            Source::Joplin if i == 0 && name == "_resources" => "Attachments".into(),
            _ => name.into_owned(),
        };
        out.push(name);
    }
    Some(out)
}

/// Copy the `source` export in `src` into the new folder `dest`, tidying
/// names and fixing links. `dest` must not exist or be empty, and must not
/// be inside `src` (or the reverse). `progress(done, total)` is called as
/// files are copied.
pub fn convert(src: &Path, dest: &Path, source: Source, progress: &mut dyn FnMut(usize, usize)) -> io::Result<Report> {
    let bad = |m: &str| io::Error::new(io::ErrorKind::InvalidInput, m.to_string());
    if dest.starts_with(src) || src.starts_with(dest) {
        return Err(bad("the new folder can't be inside the one being converted"));
    }
    if dest.exists() && std::fs::read_dir(dest)?.next().is_some() {
        return Err(bad("the new folder already has files in it"));
    }
    let files = walk(src);
    // New names, made unique ("Notes", "Notes 2"...).
    let mut taken = std::collections::HashSet::new();
    let mut plan: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(files.len());
    for rel in &files {
        let Some(mut new) = converted_path(source, rel) else { continue };
        if !taken.insert(new.to_string_lossy().to_lowercase()) {
            let stem = new.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let ext = new.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
            let mut n = 2;
            loop {
                let cand = new.with_file_name(format!("{stem} {n}{ext}"));
                if taken.insert(cand.to_string_lossy().to_lowercase()) {
                    new = cand;
                    break;
                }
                n += 1;
            }
        }
        plan.push((rel.clone(), new));
    }
    // Links are rewritten as if the files moved inside `src`, then written
    // to the same relative place in `dest`.
    let moves: Vec<(PathBuf, PathBuf)> = plan
        .iter()
        .filter(|(o, n)| o != n)
        .map(|(o, n)| (src.join(o), src.join(n)))
        .collect();
    let before: Vec<PathBuf> = plan.iter().filter(|(o, _)| vault::is_note(o)).map(|(o, _)| src.join(o)).collect();
    std::fs::create_dir_all(dest)?;
    let mut report = Report::default();
    let logseq_ctx = logseq::ctx(src);
    let mut block_refs = 0;
    let total = plan.len();
    for (i, (old, new)) in plan.iter().enumerate() {
        let to = dest.join(new);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if vault::is_note(old) {
            let Ok(text) = std::fs::read_to_string(src.join(old)) else {
                report.warnings.push(format!("{} isn't UTF-8 text; copied as it is", old.display()));
                std::fs::copy(src.join(old), &to)?;
                report.files += 1;
                continue;
            };
            let mut text = match source {
                Source::Bear => bear_tags(&text),
                Source::Logseq => {
                    let (t, n) = logseq::text(&text, &logseq_ctx);
                    block_refs += n;
                    t
                }
                _ => text,
            };
            if !moves.is_empty()
                && let Some((t, n)) =
                    crate::links::rewrite_for_moves(&text, &src.join(old), &src.join(new), src, &before, &moves)
            {
                text = t;
                report.links += n;
            }
            vault::write_atomic(&to, &text)?;
            report.notes += 1;
        } else {
            std::fs::copy(src.join(old), &to)?;
            report.files += 1;
        }
        progress(i + 1, total);
    }
    if block_refs > 0 {
        report.warnings.push(format!(
            "{block_refs} block reference(s) like ((id)) were kept as text; plain markdown has no equivalent"
        ));
    }
    Ok(report)
}
#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("jotdown-import-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn touch(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn detects_sources() {
        let cases: &[(&str, &[&str], Source)] = &[
            ("obs", &[".obsidian/app.json", "a.md"], Source::Obsidian),
            ("lsq", &["logseq/config.edn", "pages/a.md", "journals/2026_01_01.md"], Source::Logseq),
            ("sb", &["CONFIG.md", "Notes/a.md"], Source::SilverBullet),
            ("jop", &["_resources/x.png", "a.md"], Source::Joplin),
            ("not", &["Page 0123456789abcdef0123456789abcdef.md", "Sub/Other 0123456789abcdef0123456789abcde0.md"], Source::Notion),
            ("md", &["a.md", "b/c.md"], Source::Markdown),
            ("none", &["x.txt"], Source::NoNotes),
        ];
        for (name, files, want) in cases {
            let d = tmp(name);
            for f in *files {
                touch(&d, f, "x");
            }
            assert_eq!(detect(&d).source, *want, "{name}");
            let _ = std::fs::remove_dir_all(&d);
        }
        let d = tmp("empty");
        assert_eq!(detect(&d), Detected { source: Source::Empty, notes: 0 });
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn reads_obsidian_settings() {
        let d = tmp("obsset");
        touch(&d, ".obsidian/app.json", r#"{"newFileLocation": "folder", "newFileFolderPath": "Inbox", "attachmentFolderPath": "./"}"#);
        touch(&d, ".obsidian/daily-notes.json", r#"{"folder": "Journal", "format": "YYYY-MM-DD"}"#);
        let s = obsidian_settings(&d);
        assert_eq!(s.new_notes.as_deref(), Some("folder"));
        assert_eq!(s.new_notes_folder.as_deref(), Some("Inbox"));
        assert_eq!(s.attachments.as_deref(), Some("./"));
        assert_eq!(s.daily_folder.as_deref(), Some("Journal"));
        assert_eq!(s.templates_folder, None);
        // Folders Obsidian's config doesn't name are guessed (numbered names too).
        let g = tmp("obsguess");
        for d in [".obsidian", "3. Templates", "4. Assets", "attachments", "Daily"] {
            std::fs::create_dir_all(g.join(d)).unwrap();
        }
        touch(&g, ".obsidian/app.json", "{}");
        let s = obsidian_settings(&g);
        assert_eq!(s.attachments.as_deref(), Some("4. Assets"));
        assert_eq!(s.templates_folder.as_deref(), Some("3. Templates"));
        assert_eq!(s.daily_folder.as_deref(), Some("Daily"));
        let _ = std::fs::remove_dir_all(&g);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn creates_new_folder() {
        let d = tmp("new");
        let f = new_folder(&d, "Notes", true, true).unwrap();
        assert!(f.join("Welcome.md").is_file() && f.join("Daily").is_dir());
        // Not over a folder that has files; fine on an empty one.
        assert!(new_folder(&d, "Notes", true, false).is_err());
        std::fs::create_dir(d.join("Empty")).unwrap();
        assert!(new_folder(&d, "Empty", false, false).is_ok());
        assert!(new_folder(&d, "../x", false, false).is_err());
        // The welcome note parses as a note with frontmatter.
        assert!(crate::frontmatter::parse(WELCOME).is_some());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn bear_multiword_tags() {
        assert_eq!(bear_tags("#work and #big project# here\n#a b#\n# Heading #\n"), "#work and #big-project here\n#a-b\n# Heading #\n");
        assert_eq!(bear_tags("x#a b# c"), "x#a b# c");
    }

    #[test]
    fn notion_ids_stripped() {
        assert_eq!(strip_notion_id("Plan 0123456789abcdef0123456789abcdef.md"), "Plan.md");
        assert_eq!(strip_notion_id("Plan 0123456789abcdef0123456789abcdef"), "Plan");
        assert_eq!(strip_notion_id("img.png"), "img.png");
    }

    #[test]
    fn converts_notion_export() {
        let src = tmp("notion-src");
        let dest = std::env::temp_dir().join(format!("jotdown-import-notion-dest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dest);
        let id = "0123456789abcdef0123456789abcdef";
        let id2 = "0123456789abcdef0123456789abcde2";
        touch(&src, &format!("Home {id}.md"), &format!("# Home\n[Plan](Home%20{id}/Plan%20{id2}.md)\n![x](Home%20{id}/pic.png)\n"));
        touch(&src, &format!("Home {id}/Plan {id2}.md"), &format!("[back](../Home%20{id}.md)\n"));
        touch(&src, &format!("Home {id}/pic.png"), "PNG");
        touch(&src, &format!("Home {id}/Tasks {id2}.csv"), "a,b\n");
        let before: Vec<_> = walk(&src).iter().map(|p| std::fs::read(src.join(p)).unwrap()).collect();
        let mut calls = 0;
        let r = convert(&src, &dest, Source::Notion, &mut |_, _| calls += 1).unwrap();
        assert_eq!((r.notes, r.files, calls), (2, 2, 4));
        assert_eq!(std::fs::read_to_string(dest.join("Home.md")).unwrap(), "# Home\n[Plan](Home/Plan.md)\n![x](Home/pic.png)\n");
        assert_eq!(std::fs::read_to_string(dest.join("Home/Plan.md")).unwrap(), "[back](../Home.md)\n");
        assert!(dest.join("Home/Tasks.csv").is_file());
        // The source is untouched, and a non-empty destination is refused.
        let after: Vec<_> = walk(&src).iter().map(|p| std::fs::read(src.join(p)).unwrap()).collect();
        assert_eq!(before, after);
        assert!(convert(&src, &dest, Source::Notion, &mut |_, _| {}).is_err());
        assert!(convert(&src, &src.join("out"), Source::Notion, &mut |_, _| {}).is_err());
        let _ = std::fs::remove_dir_all(&src);
        let _ = std::fs::remove_dir_all(&dest);
    }

    #[test]
    fn converts_joplin_export() {
        let src = tmp("joplin-src");
        let dest = std::env::temp_dir().join(format!("jotdown-import-joplin-dest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dest);
        touch(&src, "Notebook/Note.md", "---\ntitle: Note\n---\n![](../_resources/a1b2.png)\n");
        touch(&src, "_resources/a1b2.png", "PNG");
        let r = convert(&src, &dest, Source::Joplin, &mut |_, _| {}).unwrap();
        assert_eq!(r.links, 1);
        assert_eq!(
            std::fs::read_to_string(dest.join("Notebook/Note.md")).unwrap(),
            "---\ntitle: Note\n---\n![](../Attachments/a1b2.png)\n"
        );
        assert!(dest.join("Attachments/a1b2.png").is_file());
        let _ = std::fs::remove_dir_all(&src);
        let _ = std::fs::remove_dir_all(&dest);
    }

    #[test]
    fn converts_logseq_graph() {
        let src = tmp("logseq-src");
        let dest = std::env::temp_dir().join(format!("jotdown-import-logseq-dest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dest);
        touch(&src, "logseq/config.edn", "{:journal/page-title-format \"MMM do, yyyy\"}");
        touch(&src, "pages/Work___Plan.md", "tags:: work\n\n- see ![shot](../assets/shot.png) and [[Dec 9th, 2026]]\n");
        touch(&src, "journals/2026_12_09.md", "- worked on [[Work/Plan]] ((abc))\n");
        touch(&src, "assets/shot.png", "PNG");
        let r = convert(&src, &dest, Source::Logseq, &mut |_, _| {}).unwrap();
        assert_eq!((r.notes, r.files), (2, 1));
        assert_eq!(
            std::fs::read_to_string(dest.join("Work/Plan.md")).unwrap(),
            "---\ntags: [work]\n---\n- see ![shot](../Attachments/shot.png) and [[2026-12-09]]\n"
        );
        assert!(dest.join("Daily/2026-12-09.md").is_file());
        assert!(dest.join("Attachments/shot.png").is_file());
        assert!(!dest.join("logseq").exists());
        assert_eq!(r.warnings.len(), 1);
        let _ = std::fs::remove_dir_all(&src);
        let _ = std::fs::remove_dir_all(&dest);
    }
}
