//! First-launch setup and importing: what kind of notes folder a directory
//! is, the Obsidian settings worth carrying over, and creating a new
//! Jotdown folder.

use std::io;
use std::path::{Path, PathBuf};

use crate::links::json_string;
use crate::vault;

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

/// Read `.obsidian/app.json`, `daily-notes.json` and `templates.json`.
pub fn obsidian_settings(vault: &Path) -> ObsidianSettings {
    let read = |f: &str| std::fs::read_to_string(vault.join(".obsidian").join(f)).ok();
    let nonempty = |s: Option<String>| s.filter(|s| !s.trim().is_empty());
    let app = read("app.json").unwrap_or_default();
    let new_notes = json_string(&app, "newFileLocation").filter(|v| matches!(v.as_str(), "root" | "current" | "folder"));
    ObsidianSettings {
        new_notes_folder: nonempty(json_string(&app, "newFileFolderPath")),
        new_notes,
        attachments: nonempty(json_string(&app, "attachmentFolderPath")),
        daily_folder: nonempty(read("daily-notes.json").and_then(|j| json_string(&j, "folder"))),
        templates_folder: nonempty(read("templates.json").and_then(|j| json_string(&j, "folder"))),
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
pub const STARTER_FOLDERS: &[&str] = &["attachments", "Daily", "Templates"];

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
}
