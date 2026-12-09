//! UniFFI bindings over `jotdown-core` for the Android app.
//!
//! Calls are coarse (one call returns a whole result) and every text range
//! is converted from core's UTF-8 byte offsets to the UTF-16 indices that
//! Android strings use.

use jotdown_core::markdown;

uniffi::setup_scaffolding!();

/// Mirror of `core::markdown::Style`. The `From` match is exhaustive, so a
/// new core style fails to compile here until it is mapped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SpanStyle {
    Heading { level: u8 },
    Strong,
    Emphasis,
    Strike,
    Code,
    CodeBlock,
    Link,
    Image,
    Quote,
    Syntax,
    TaskOpen,
    TaskDone,
    ListMark,
    Rule,
    Frontmatter,
    FmFence,
    FmKey,
    FmTag,
    Table,
}

impl From<markdown::Style> for SpanStyle {
    fn from(s: markdown::Style) -> Self {
        use markdown::Style as S;
        match s {
            S::Heading(level) => Self::Heading { level },
            S::Strong => Self::Strong,
            S::Emphasis => Self::Emphasis,
            S::Strike => Self::Strike,
            S::Code => Self::Code,
            S::CodeBlock => Self::CodeBlock,
            S::Link => Self::Link,
            S::Image => Self::Image,
            S::Quote => Self::Quote,
            S::Syntax => Self::Syntax,
            S::TaskOpen => Self::TaskOpen,
            S::TaskDone => Self::TaskDone,
            S::ListMark => Self::ListMark,
            S::Rule => Self::Rule,
            S::Frontmatter => Self::Frontmatter,
            S::FmFence => Self::FmFence,
            S::FmKey => Self::FmKey,
            S::FmTag => Self::FmTag,
            S::Table => Self::Table,
        }
    }
}

/// A styled range in UTF-16 code units, `start..end`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Span {
    pub start: u32,
    pub end: u32,
    pub style: SpanStyle,
}

/// Maps UTF-8 byte offsets in `text` to UTF-16 indices. Built once per call
/// so converting many ranges stays linear.
struct Utf16Map(Vec<u32>);

impl Utf16Map {
    fn new(text: &str) -> Self {
        let mut map = vec![0u32; text.len() + 1];
        let mut u16_pos = 0u32;
        for (byte, ch) in text.char_indices() {
            map[byte] = u16_pos;
            u16_pos += ch.len_utf16() as u32;
        }
        map[text.len()] = u16_pos;
        Self(map)
    }

    fn get(&self, byte: usize) -> u32 {
        self.0[byte]
    }
}

fn convert(text: &str, spans: Vec<markdown::Span>) -> Vec<Span> {
    let map = Utf16Map::new(text);
    spans
        .into_iter()
        .map(|s| Span {
            start: map.get(s.range.start),
            end: map.get(s.range.end),
            style: s.style.into(),
        })
        .collect()
}

/// Live-preview spans for a whole note.
#[uniffi::export]
pub fn analyze(text: String) -> Vec<Span> {
    convert(&text, markdown::analyze(&text))
}

/// Spans for a self-contained run of whole blocks; `doc_start` says whether
/// it begins at the top of the note (only there does frontmatter count).
#[uniffi::export]
pub fn analyze_region(text: String, doc_start: bool) -> Vec<Span> {
    convert(&text, markdown::analyze_region(&text, doc_start))
}

/// The core library version, to check the native library loaded.
#[uniffi::export]
pub fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

// ---- Vault: folder listing and file operations ----

use jotdown_core::vault;
use std::path::Path;

/// A failed file operation. Flat, so Kotlin gets the text as the exception message.
#[derive(Debug, uniffi::Error)]
#[uniffi(flat_error)]
pub enum VaultError {
    Io(String),
}

impl std::fmt::Display for VaultError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(message) => f.write_str(message),
        }
    }
}

impl From<std::io::Error> for VaultError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

type VResult<T> = Result<T, VaultError>;

fn path_string(p: std::path::PathBuf) -> String {
    p.to_string_lossy().into_owned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SortOrder {
    Name,
    /// Notes most recently modified first (folders stay first, by name).
    Modified,
}

/// One row of a folder listing.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Entry {
    pub path: String,
    /// Folder name, or note name without `.md`.
    pub name: String,
    pub is_dir: bool,
    /// An Obsidian Bases `.base` file.
    pub is_base: bool,
    /// A sync-client conflict copy.
    pub is_conflict: bool,
}

/// One folder level: folders first, then notes and `.base` files. Hidden
/// entries, sync temp files and other file types are left out.
#[uniffi::export]
pub fn list_dir(dir: String, sort: SortOrder) -> VResult<Vec<Entry>> {
    let sort = match sort {
        SortOrder::Name => vault::Sort::Name,
        SortOrder::Modified => vault::Sort::Modified,
    };
    Ok(vault::list_dir_sorted(Path::new(&dir), sort)?
        .into_iter()
        .map(|e| Entry {
            name: e.name(),
            is_dir: e.is_dir,
            is_base: !e.is_dir && vault::is_base(&e.path),
            is_conflict: vault::is_conflict(&e.path),
            path: path_string(e.path),
        })
        .collect())
}

/// Every subfolder of `dir` (hidden ones left out), by name. For the
/// folder chooser, which also walks folders outside any vault.
#[uniffi::export]
pub fn list_subdirs(dir: String) -> VResult<Vec<Entry>> {
    Ok(list_dir(dir, SortOrder::Name)?.into_iter().filter(|e| e.is_dir).collect())
}

/// Creates an empty note `name.md` in `dir` (numbered if taken); returns its path.
#[uniffi::export]
pub fn create_note(dir: String, name: String) -> VResult<String> {
    Ok(path_string(vault::create_note(Path::new(&dir), &name)?))
}

#[uniffi::export]
pub fn create_dir(parent: String, name: String) -> VResult<String> {
    Ok(path_string(vault::create_dir(Path::new(&parent), &name)?))
}

/// Renames in place (notes keep `.md`); never overwrites. Returns the new path.
#[uniffi::export]
pub fn rename(path: String, new_name: String) -> VResult<String> {
    Ok(path_string(vault::rename(Path::new(&path), &new_name)?))
}

/// Moves into `dest_dir`, keeping the name; never overwrites.
#[uniffi::export]
pub fn move_into(path: String, dest_dir: String) -> VResult<String> {
    Ok(path_string(vault::move_into(Path::new(&path), Path::new(&dest_dir))?))
}

fn describe(e: std::io::Error) -> VaultError {
    VaultError::Io(vault::describe_io_error(&e))
}

/// A note's text for editing: BOM dropped, CRLF turned into LF (`write_note`
/// restores both). Refuses files that aren't UTF-8.
#[uniffi::export]
pub fn read_note(path: String) -> VResult<String> {
    vault::read(&path).map_err(describe)
}

/// Saves atomically, keeping the file's BOM and line endings.
#[uniffi::export]
pub fn write_note(path: String, text: String) -> VResult<()> {
    vault::write_note(&path, &text).map_err(describe)
}

/// Moves into `<vault>/.trash/`; nothing is deleted.
#[uniffi::export]
pub fn trash(vault_dir: String, path: String) -> VResult<String> {
    Ok(path_string(vault::trash(Path::new(&vault_dir), Path::new(&path))?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16_slice(text: &str, s: &Span) -> String {
        let units: Vec<u16> = text.encode_utf16().collect();
        String::from_utf16(&units[s.start as usize..s.end as usize]).unwrap()
    }

    /// Every converted span covers the same text as the byte range it came from.
    fn check(text: &str) {
        let raw = markdown::analyze(text);
        let conv = analyze(text.to_string());
        assert_eq!(raw.len(), conv.len());
        for (r, c) in raw.iter().zip(&conv) {
            assert_eq!(&text[r.range.clone()], utf16_slice(text, c), "{text:?}");
            assert_eq!(SpanStyle::from(r.style), c.style);
        }
    }

    #[test]
    fn ascii_offsets_unchanged() {
        let text = "# Hi\n\n**bold** and `code`\n";
        let raw = markdown::analyze(text);
        let conv = analyze(text.to_string());
        for (r, c) in raw.iter().zip(&conv) {
            assert_eq!((r.range.start as u32, r.range.end as u32), (c.start, c.end));
        }
        assert!(conv.contains(&Span { start: 0, end: 2, style: SpanStyle::Syntax }));
    }

    #[test]
    fn emoji_cjk_crlf() {
        check("# 😀 café\r\n\r\n**日本語** and *ü😀ü*\r\n- [ ] tâsk 👍🏽\r\n");
        check("---\r\ntags: [é, 😀]\r\n---\r\n> quote 漢字 `c😀de`\n\n| a | 😀 |\n|---|---|\n| ü | x |\n");
    }

    #[test]
    fn region_matches_whole() {
        let text = "😀 para\n\n## head 日本\n";
        assert_eq!(analyze_region(text.to_string(), true), analyze(text.to_string()));
    }
}

#[cfg(test)]
mod vault_tests {
    use super::*;

    fn temp_vault(tag: &str) -> String {
        let dir = std::env::temp_dir().join(format!("jotdown-ffi-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.to_string_lossy().into_owned()
    }

    #[test]
    fn create_list_rename_move_trash() {
        let v = temp_vault("ops");
        let note = create_note(v.clone(), "Café 😀".into()).unwrap();
        let dir = create_dir(v.clone(), "Folder".into()).unwrap();
        std::fs::write(format!("{v}/.hidden.md"), "").unwrap();
        std::fs::write(format!("{v}/photo.png"), "").unwrap();
        std::fs::write(format!("{v}/x.base"), "").unwrap();

        let names: Vec<_> = list_dir(v.clone(), SortOrder::Name).unwrap().into_iter().map(|e| (e.name, e.is_dir, e.is_base)).collect();
        assert_eq!(names, [("Folder".into(), true, false), ("Café 😀".into(), false, false), ("x".into(), false, true)]);
        assert_eq!(list_subdirs(v.clone()).unwrap().len(), 1);

        let renamed = rename(note, "Renamed".into()).unwrap();
        assert!(renamed.ends_with("/Renamed.md"));
        let moved = move_into(renamed, dir.clone()).unwrap();
        assert_eq!(moved, format!("{dir}/Renamed.md"));
        assert!(matches!(move_into(dir.clone(), dir.clone()), Err(VaultError::Io(_))));

        let trashed = trash(v.clone(), moved).unwrap();
        assert_eq!(trashed, format!("{v}/.trash/Folder/Renamed.md"));
        assert!(list_dir(dir, SortOrder::Name).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&v);
    }

    #[test]
    fn errors_carry_a_message() {
        let err = list_dir("/no/such/dir".into(), SortOrder::Name).unwrap_err();
        assert!(!err.to_string().is_empty());
    }
}

#[cfg(test)]
mod note_tests {
    use super::*;

    #[test]
    fn round_trip_keeps_bom_and_crlf() {
        let dir = std::env::temp_dir().join(format!("jotdown-ffi-note-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("n.md");
        std::fs::write(&p, b"\xEF\xBB\xBFa\r\nb\r\n").unwrap();
        let path = p.to_string_lossy().into_owned();
        let text = read_note(path.clone()).unwrap();
        assert_eq!(text, "a\nb\n");
        write_note(path.clone(), format!("{text}c 😀\n")).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), "\u{feff}a\r\nb\r\nc 😀\r\n".as_bytes());

        std::fs::write(&p, b"\xff\xfe bad").unwrap();
        let err = read_note(path).unwrap_err().to_string();
        assert!(err.contains("UTF-8"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
