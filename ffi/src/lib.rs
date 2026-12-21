//! UniFFI bindings over `jotdown-core` for the Android app.
//!
//! Calls are coarse (one call returns a whole result) and every text range
//! is converted from core's UTF-8 byte offsets to the UTF-16 indices that
//! Android strings use.

use jotdown_core::markdown;

uniffi::setup_scaffolding!();

mod jni;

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

// ---- OpenCloud sync: planning and state (HTTP is done in Kotlin) ----

use jotdown_core::sync;
use std::sync::Mutex;

/// One entry of the server listing, path relative to the synced folder.
#[derive(Debug, Clone, uniffi::Record)]
pub struct SyncRemote {
    pub path: String,
    pub is_dir: bool,
    pub etag: String,
    pub size: u64,
    /// False for a folder whose etag matched the state, so it wasn't listed.
    pub listed: bool,
}

/// What to do next; see `jotdown_core::sync::Action`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SyncAction {
    MkdirRemote { path: String },
    MkdirLocal { path: String },
    RenameLocal { from: String, to: String },
    Upload { path: String, if_match: Option<String> },
    /// `expect_size`/`expect_mtime` < 0: the local file must be absent.
    Download { path: String, expect_size: i64, expect_mtime: i64 },
    Adopt { path: String, copy: String },
    DeleteRemote { path: String, if_match: String },
    MoveRemote { from: String, to: String, if_match: String },
    DeleteLocal { path: String, expect_size: i64, expect_mtime: i64 },
    RmdirRemote { path: String },
    RmdirLocal { path: String },
    ForgetFile { path: String },
    ForgetDir { path: String },
}

impl From<sync::Action> for SyncAction {
    fn from(a: sync::Action) -> Self {
        use sync::Action as A;
        match a {
            A::MkdirRemote { path } => Self::MkdirRemote { path },
            A::MkdirLocal { path } => Self::MkdirLocal { path },
            A::RenameLocal { from, to } => Self::RenameLocal { from, to },
            A::Upload { path, if_match } => Self::Upload { path, if_match },
            A::Download { path, expect } => {
                let (s, m) = expect.map_or((-1, -1), |(s, m)| (s as i64, m));
                Self::Download { path, expect_size: s, expect_mtime: m }
            }
            A::Adopt { path, copy } => Self::Adopt { path, copy },
            A::DeleteRemote { path, if_match } => Self::DeleteRemote { path, if_match },
            A::MoveRemote { from, to, if_match } => Self::MoveRemote { from, to, if_match },
            A::DeleteLocal { path, expect: (s, m) } => Self::DeleteLocal { path, expect_size: s as i64, expect_mtime: m },
            A::RmdirRemote { path } => Self::RmdirRemote { path },
            A::RmdirLocal { path } => Self::RmdirLocal { path },
            A::ForgetFile { path } => Self::ForgetFile { path },
            A::ForgetDir { path } => Self::ForgetDir { path },
        }
    }
}

/// The record of the last sync, loaded from and saved to `path`.
#[derive(uniffi::Object)]
pub struct SyncState {
    path: String,
    state: Mutex<sync::State>,
}

impl SyncState {
    fn lock(&self) -> std::sync::MutexGuard<'_, sync::State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[uniffi::export]
impl SyncState {
    #[uniffi::constructor]
    pub fn new(path: String) -> VResult<std::sync::Arc<Self>> {
        let state = sync::State::load(Path::new(&path))?;
        Ok(std::sync::Arc::new(Self { path, state: Mutex::new(state) }))
    }

    pub fn save(&self) -> VResult<()> {
        Ok(self.lock().save(Path::new(&self.path))?)
    }

    /// The folder's etag at the last complete sync, if any ("" is the root).
    pub fn dir_etag(&self, path: String) -> Option<String> {
        self.lock().dirs.get(&path).cloned()
    }

    pub fn record_dir(&self, path: String, etag: String) {
        self.lock().dirs.insert(path, etag);
    }

    pub fn forget_dir(&self, path: String) {
        self.lock().dirs.remove(&path);
    }

    /// After an upload or download: the server's etag and the local file as written.
    pub fn record_file(&self, path: String, etag: String, size: u64, mtime: i64, hash: u64) {
        self.lock().files.insert(path, sync::Base { etag, size, mtime, hash });
    }

    pub fn forget_file(&self, path: String) {
        self.lock().files.remove(&path);
    }

    pub fn file_count(&self) -> u64 {
        self.lock().files.len() as u64
    }

    /// Scans the local folder `root` and plans against `remote`.
    pub fn plan(&self, root: String, remote: Vec<SyncRemote>, label: String) -> VResult<Vec<SyncAction>> {
        let state = self.lock().clone();
        let local = sync::scan_local(Path::new(&root), &state)?;
        let remote: Vec<sync::RemoteEntry> = remote
            .into_iter()
            .map(|r| sync::RemoteEntry { path: r.path, is_dir: r.is_dir, etag: r.etag, size: r.size, listed: r.listed })
            .collect();
        Ok(sync::plan(&local, &remote, &state, &label).into_iter().map(Into::into).collect())
    }
}

#[cfg(test)]
mod sync_tests {
    use super::*;

    #[test]
    fn plan_through_ffi() {
        let dir = std::env::temp_dir().join(format!("jotdown-ffi-sync-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("local")).unwrap();
        std::fs::write(dir.join("local/new.md"), "x").unwrap();
        let st = SyncState::new(dir.join("state").to_string_lossy().into_owned()).unwrap();
        let remote = vec![SyncRemote { path: "r.md".into(), is_dir: false, etag: "e".into(), size: 1, listed: true }];
        let acts = st.plan(dir.join("local").to_string_lossy().into_owned(), remote, "L".into()).unwrap();
        assert_eq!(
            acts,
            [
                SyncAction::Upload { path: "new.md".into(), if_match: None },
                SyncAction::Download { path: "r.md".into(), expect_size: -1, expect_mtime: -1 },
            ]
        );
        st.record_file("r.md".into(), "e".into(), 1, 5, 9);
        st.record_dir("".into(), "R".into());
        st.save().unwrap();
        let again = SyncState::new(dir.join("state").to_string_lossy().into_owned()).unwrap();
        assert_eq!(again.file_count(), 1);
        assert_eq!(again.dir_etag("".into()), Some("R".into()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ---- Formatting commands (the Android format bar) ----

use jotdown_core::format;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FormatCommand {
    Bold,
    Italic,
    Strike,
    Code,
    Link,
    Heading,
    Quote,
    Bullet,
    Task,
    Numbered,
    Indent,
    Outdent,
}

/// Replace UTF-16 `[start, end)` with `insert`, then select `[sel_start, sel_end)`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FormatChange {
    pub start: u32,
    pub end: u32,
    pub insert: String,
    pub sel_start: u32,
    pub sel_end: u32,
}

/// UTF-16 index → byte offset in `text` (clamped, on a char boundary).
fn byte_at(text: &str, utf16: u32) -> usize {
    let mut units = 0u32;
    for (i, ch) in text.char_indices() {
        if units >= utf16 {
            return i;
        }
        units += ch.len_utf16() as u32;
    }
    text.len()
}

fn utf16_len(s: &str) -> u32 {
    s.encode_utf16().count() as u32
}

/// Applies a format-bar command to `text` with the selection (UTF-16).
#[uniffi::export]
pub fn format_text(text: String, sel_start: u32, sel_end: u32, command: FormatCommand) -> FormatChange {
    let (a, b) = (sel_start.min(sel_end), sel_start.max(sel_end));
    let sel = byte_at(&text, a)..byte_at(&text, b);
    use FormatCommand as C;
    let c = match command {
        C::Bold => format::wrap(&text, sel, "**"),
        C::Italic => format::wrap(&text, sel, "*"),
        C::Strike => format::wrap(&text, sel, "~~"),
        C::Code => format::wrap(&text, sel, "`"),
        C::Link => format::link(&text, sel),
        C::Heading => format::cycle_heading(&text, sel),
        C::Quote => format::toggle_quote(&text, sel),
        C::Bullet => format::toggle_list(&text, sel, format::ListKind::Bullet),
        C::Task => format::toggle_list(&text, sel, format::ListKind::Task),
        C::Numbered => format::toggle_list(&text, sel, format::ListKind::Numbered),
        C::Indent => format::indent(&text, sel, false),
        C::Outdent => format::indent(&text, sel, true),
    };
    let out = format::apply(&text, &c);
    FormatChange {
        start: utf16_len(&text[..c.range.start]),
        end: utf16_len(&text[..c.range.end]),
        insert: c.insert.clone(),
        sel_start: utf16_len(&out[..c.sel.start]),
        sel_end: utf16_len(&out[..c.sel.end]),
    }
}

#[cfg(test)]
mod format_tests {
    use super::*;

    #[test]
    fn utf16_offsets_round_trip() {
        // "😀 " is 3 UTF-16 units; select "word".
        let c = format_text("😀 word".into(), 3, 7, FormatCommand::Bold);
        assert_eq!((c.start, c.end, c.insert.as_str(), c.sel_start, c.sel_end), (3, 7, "**word**", 5, 9));
        let c = format_text("😀\nx".into(), 4, 4, FormatCommand::Task);
        assert_eq!((c.start, c.end, c.insert.as_str()), (3, 4, "- [ ] x"));
    }
}

/// Enter at `cursor` (UTF-16): the list continuation or ending to apply
/// instead of a plain newline, or `None` for a plain newline.
#[uniffi::export]
pub fn format_enter(text: String, cursor: u32) -> Option<FormatChange> {
    let c = format::enter(&text, byte_at(&text, cursor))?;
    let out = format::apply(&text, &c);
    Some(FormatChange {
        start: utf16_len(&text[..c.range.start]),
        end: utf16_len(&text[..c.range.end]),
        insert: c.insert.clone(),
        sel_start: utf16_len(&out[..c.sel.start]),
        sel_end: utf16_len(&out[..c.sel.end]),
    })
}

// ---- Search and quick open ----

use jotdown_core::search;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

/// Lower-cased note texts by path.
type Texts = HashMap<PathBuf, Arc<str>>;

/// One search result.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SearchHit {
    pub path: String,
    /// Note name, without `.md`.
    pub name: String,
    /// Folder relative to the vault ("" at the top).
    pub folder: String,
    /// For matches in the text: the matching line, shortened.
    pub snippet: Option<String>,
}

/// The vault's notes for searching. Names are listed when it's made; note
/// texts (lower-cased, as the Linux sidebar filter keeps them) load with
/// [`NoteIndex::load_texts`], off the main thread, after which text and
/// `#tag` matches appear too.
#[derive(uniffi::Object)]
pub struct NoteIndex {
    root: PathBuf,
    notes: Vec<PathBuf>,
    texts: Mutex<Option<Arc<Texts>>>,
}

#[uniffi::export]
impl NoteIndex {
    #[uniffi::constructor]
    pub fn new(root: String) -> Arc<Self> {
        let root = PathBuf::from(root);
        let notes = vault::all_notes(&root);
        Arc::new(Self { root, notes, texts: Mutex::new(None) })
    }

    pub fn note_count(&self) -> u64 {
        self.notes.len() as u64
    }

    /// Reads every note's text (lower-cased). Slow for big vaults: call it off the main thread.
    pub fn load_texts(&self) {
        let map: Texts = self
            .notes
            .iter()
            .filter_map(|p| vault::read(p).ok().map(|t| (p.clone(), Arc::from(t.to_lowercase()))))
            .collect();
        *self.texts.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(map));
    }

    pub fn texts_loaded(&self) -> bool {
        self.texts.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    /// Best matches for `query` (the Linux sidebar filter's rules): names
    /// containing it, then texts containing it, then fuzzy name matches;
    /// `#tag` lists notes with that tag. Text matches get a snippet.
    pub fn search(&self, query: String, limit: u32) -> Vec<SearchHit> {
        let texts = self.texts.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let paths = search::filter_notes(&self.root, &self.notes, &query, |p| texts.as_ref()?.get(p).cloned(), limit as usize);
        let lower = query.trim().to_lowercase();
        paths
            .into_iter()
            .map(|p| {
                let name = vault::display_name(&p, false);
                let in_name = name.to_lowercase().contains(&lower);
                let snippet = if in_name || lower.starts_with('#') || lower.chars().count() < 2 {
                    None
                } else {
                    vault::read(&p).ok().and_then(|t| search::matching_line(&t, &query))
                };
                let folder = p
                    .parent()
                    .and_then(|d| d.strip_prefix(&self.root).ok())
                    .map(|d| d.to_string_lossy().into_owned())
                    .unwrap_or_default();
                SearchHit { path: path_string(p), name, folder, snippet }
            })
            .collect()
    }
}

#[cfg(test)]
mod search_tests {
    use super::*;

    #[test]
    fn names_then_text_then_tags() {
        let dir = std::env::temp_dir().join(format!("jotdown-ffi-search-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Work")).unwrap();
        std::fs::write(dir.join("Groceries.md"), "milk and eggs\n").unwrap();
        std::fs::write(dir.join("Work/Plan.md"), "---\ntags: [project]\n---\nBuy MILK for the office\n").unwrap();
        let idx = NoteIndex::new(dir.to_string_lossy().into_owned());
        assert_eq!(idx.note_count(), 2);
        // Before texts load: names only.
        let hits = idx.search("plan".into(), 10);
        assert_eq!((hits.len(), hits[0].name.as_str(), hits[0].folder.as_str()), (1, "Plan", "Work"));
        assert!(idx.search("milk".into(), 10).is_empty());
        idx.load_texts();
        let hits = idx.search("milk".into(), 10);
        assert_eq!(hits.len(), 2);
        assert!(hits.iter().any(|h| h.snippet.as_deref() == Some("Buy MILK for the office")));
        assert_eq!(idx.search("#project".into(), 10)[0].name, "Plan");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ---- Links between notes ----

use jotdown_core::links;

/// Where a tapped link goes.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum LinkTarget {
    /// An existing note: open it.
    Note { path: String },
    /// A wikilink to a note that doesn't exist yet: create it, then open it.
    NewNote { path: String },
    /// Another file in the vault (PDF, image…): open it in its app.
    File { path: String },
    /// A web address or other URL with a scheme: open it in the browser.
    External { url: String },
}

/// A `[[` suggestion: the note's name, and its path in the vault without `.md`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NoteSuggestion {
    pub name: String,
    pub rel: String,
}

#[uniffi::export]
impl NoteIndex {
    /// Resolves a link's raw text (`[t](x.md)`, `[[Note|alias]]`, `<url>`) written in `from`.
    pub fn resolve_link(&self, raw: String, from: String) -> Option<LinkTarget> {
        let link = links::parse(&raw)?;
        if let links::Link::Url(u) = &link
            && links::is_external(u)
        {
            return Some(LinkTarget::External { url: u.clone() });
        }
        Some(match links::resolve(&link, Path::new(&from), &self.root, &self.notes)? {
            links::Target::Note(p) => LinkTarget::Note { path: path_string(p) },
            links::Target::NewNote(p) => LinkTarget::NewNote { path: path_string(p) },
            links::Target::File(p) => LinkTarget::File { path: path_string(p) },
            links::Target::External(url) => LinkTarget::External { url },
        })
    }

    /// Note names for `[[query` (fuzzy, best first).
    pub fn suggest(&self, query: String, limit: u32) -> Vec<NoteSuggestion> {
        links::suggest(&query, &self.root, &self.notes, limit as usize)
            .into_iter()
            .map(|(name, rel)| NoteSuggestion { name, rel })
            .collect()
    }
}

#[cfg(test)]
mod link_tests {
    use super::*;

    #[test]
    fn resolve_and_suggest() {
        let dir = std::env::temp_dir().join(format!("jotdown-ffi-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Work")).unwrap();
        std::fs::write(dir.join("Home.md"), "").unwrap();
        std::fs::write(dir.join("Work/Plan one.md"), "").unwrap();
        let idx = NoteIndex::new(dir.to_string_lossy().into_owned());
        let from = dir.join("Home.md").to_string_lossy().into_owned();
        let plan = dir.join("Work/Plan one.md").to_string_lossy().into_owned();
        assert_eq!(idx.resolve_link("[[plan one]]".into(), from.clone()), Some(LinkTarget::Note { path: plan.clone() }));
        assert_eq!(idx.resolve_link("[p](Work/Plan%20one.md)".into(), from.clone()), Some(LinkTarget::Note { path: plan }));
        assert!(matches!(idx.resolve_link("[[Missing]]".into(), from.clone()), Some(LinkTarget::NewNote { .. })));
        assert_eq!(
            idx.resolve_link("[w](https://example.org)".into(), from),
            Some(LinkTarget::External { url: "https://example.org".into() })
        );
        assert_eq!(idx.suggest("pla".into(), 5)[0], NoteSuggestion { name: "Plan one".into(), rel: "Work/Plan one".into() });
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ---- Images ----

/// The image file a line holding only an image points at (`![a](p.png)`,
/// `![[p.png]]`), if it exists. `from` is the note, for relative paths.
#[uniffi::export]
pub fn image_file(line: String, from: String, vault_dir: String) -> Option<String> {
    let link = links::image_line(&line)?;
    links::resolve_image(&link, Path::new(&from), Path::new(&vault_dir)).map(path_string)
}

/// Where a new image named `name` goes for `note`: the attachments folder
/// (Obsidian's setting if there is one), numbered if the name is taken.
/// The folder is created.
#[uniffi::export]
pub fn attachment_path(vault_dir: String, note: String, name: String) -> VResult<String> {
    let dir = links::attachment_dir(Path::new(&vault_dir), Path::new(&note));
    std::fs::create_dir_all(&dir)?;
    Ok(path_string(links::unique_path(&dir, &name)))
}

/// Markdown embedding `image` in `note`: `![](relative%20path.png)`.
#[uniffi::export]
pub fn image_markdown(note: String, image: String) -> String {
    links::image_markdown(Path::new(&note), Path::new(&image))
}

#[cfg(test)]
mod image_tests {
    use super::*;

    #[test]
    fn attach_and_find() {
        let dir = std::env::temp_dir().join(format!("jotdown-ffi-img-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let v = dir.to_string_lossy().into_owned();
        let note = dir.join("Note.md").to_string_lossy().into_owned();
        let p = attachment_path(v.clone(), note.clone(), "pic one.png".into()).unwrap();
        assert!(p.ends_with("/Attachments/pic one.png"));
        std::fs::write(&p, b"x").unwrap();
        let md = image_markdown(note.clone(), p.clone());
        assert_eq!(md, "![](Attachments/pic%20one.png)");
        assert_eq!(image_file(md, note.clone(), v.clone()), Some(p.clone()));
        assert_eq!(image_file("![[pic one.png]]".into(), note.clone(), v.clone()), Some(p));
        assert!(attachment_path(v, note, "pic one.png".into()).unwrap().ends_with("pic one 1.png"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ---- Tables ----

/// A table for drawing: rows of cell text with inline markdown removed
/// (row 0 is the header; the delimiter row is left out), and each column's
/// alignment (0 left, 1 center, 2 right).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TableData {
    pub rows: Vec<Vec<String>>,
    pub aligns: Vec<u8>,
}

/// Parses a table's source (its lines joined with `\n`).
#[uniffi::export]
pub fn parse_table(source: String) -> Option<TableData> {
    let lines: Vec<&str> = source.split('\n').collect();
    let t = jotdown_core::table::Table::parse(&lines)?;
    Some(TableData {
        rows: t.rows.iter().map(|r| r.iter().map(|c| markdown::render_inline(c).0).collect()).collect(),
        aligns: t
            .aligns
            .iter()
            .map(|a| match a {
                markdown::Align::Left => 0,
                markdown::Align::Center => 1,
                markdown::Align::Right => 2,
            })
            .collect(),
    })
}

/// One edit from the drawn-table editor. Rows count the header as 0 and
/// leave out the delimiter line.
#[derive(Debug, Clone, uniffi::Enum)]
pub enum TableOp {
    SetCell { row: u32, col: u32, text: String },
    /// An empty body row that becomes row `at`.
    InsertRow { at: u32 },
    DeleteRow { row: u32 },
    MoveRow { from: u32, to: u32 },
    /// An empty column that becomes column `at`.
    InsertCol { at: u32 },
    DeleteCol { col: u32 },
    MoveCol { from: u32, to: u32 },
}

/// Applies `op` to the table with markdown `source` (lines joined with
/// `\n`). Returns its new markdown, aligned, or None when nothing changed.
#[uniffi::export]
pub fn edit_table(source: String, op: TableOp) -> Option<String> {
    let lines: Vec<&str> = source.split('\n').collect();
    let mut t = jotdown_core::table::Table::parse(&lines)?;
    let u = |n: u32| n as usize;
    let changed = match op {
        TableOp::SetCell { row, col, text } => {
            let before = t.rows.get(u(row))?.get(u(col))?.clone();
            t.set_cell(u(row), u(col), &text);
            t.rows[u(row)][u(col)] != before
        }
        TableOp::InsertRow { at } => (t.insert_row(u(at)), true).1,
        TableOp::DeleteRow { row } => t.delete_row(u(row)),
        TableOp::MoveRow { from, to } => t.move_row(u(from), u(to)),
        TableOp::InsertCol { at } => (t.insert_col(u(at)), true).1,
        TableOp::DeleteCol { col } => t.delete_col(u(col)),
        TableOp::MoveCol { from, to } => t.move_col(u(from), u(to)),
    };
    changed.then(|| t.to_markdown())
}

/// The table's cells as markdown source (row 0 the header), for editing.
#[uniffi::export]
pub fn table_source_cells(source: String) -> Option<Vec<Vec<String>>> {
    let lines: Vec<&str> = source.split('\n').collect();
    Some(jotdown_core::table::Table::parse(&lines)?.rows)
}

#[cfg(test)]
mod table_tests {
    use super::*;

    #[test]
    fn edits_tables() {
        let src = "| a | b |\n|---|---|\n| 1 | 2 |".to_string();
        let set = edit_table(src.clone(), TableOp::SetCell { row: 1, col: 1, text: "x|y".into() }).unwrap();
        assert_eq!(set, "| a   | b    |\n| --- | ---- |\n| 1   | x\\|y |");
        assert_eq!(edit_table(src.clone(), TableOp::SetCell { row: 1, col: 1, text: " 2 ".into() }), None);
        let row = edit_table(src.clone(), TableOp::InsertRow { at: 2 }).unwrap();
        assert_eq!(table_source_cells(row).unwrap().len(), 3);
        assert_eq!(edit_table(src.clone(), TableOp::DeleteRow { row: 0 }), None, "header stays");
        let col = edit_table(src.clone(), TableOp::MoveCol { from: 1, to: 0 }).unwrap();
        assert_eq!(table_source_cells(col).unwrap()[0], ["b", "a"]);
        assert_eq!(edit_table(src, TableOp::SetCell { row: 5, col: 0, text: "z".into() }), None);
    }

    #[test]
    fn parses_and_renders_cells() {
        let t = parse_table("| Name | **Qty** |\n|:--|--:|\n| a \\| b | `2` |".into()).unwrap();
        assert_eq!(t.rows, vec![vec!["Name".to_string(), "Qty".into()], vec!["a | b".into(), "2".into()]]);
        assert_eq!(t.aligns, vec![0, 2]);
    }
}

// ---- Quick capture (share target) ----

use jotdown_core::capture;

/// Appends a share to the vault's inbox note (created if missing); returns
/// the inbox's path. `line` is used as given when set (an embedded image),
/// else the entry is made from `text` and `subject`.
#[uniffi::export]
pub fn inbox_add(vault_dir: String, text: String, subject: Option<String>, line: Option<String>) -> VResult<String> {
    let path = Path::new(&vault_dir).join(capture::INBOX);
    let existing = match vault::read(&path) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(describe(e)),
    };
    // An embedded image gets a blank line before it, so it isn't read as part of a list item.
    let entry = match line {
        Some(l) => format!("\n{l}"),
        None => capture::entry(&text, subject.as_deref()),
    };
    vault::write_note(&path, &capture::append(existing.as_deref(), &entry)).map_err(describe)?;
    Ok(path_string(path))
}

/// The inbox note's path (for embedding a shared image relative to it).
#[uniffi::export]
pub fn inbox_path(vault_dir: String) -> String {
    path_string(Path::new(&vault_dir).join(capture::INBOX))
}

// ---- Tasks view ----

use jotdown_core::tasks;

/// A task in some note.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TaskItem {
    pub path: String,
    /// Note name and folder, for grouping.
    pub name: String,
    pub folder: String,
    pub line: u32,
    pub done: bool,
    /// The task's text as written (for ticking it later).
    pub raw: String,
    /// The text with inline markdown removed, for display.
    pub shown: String,
    pub indent: u32,
}

#[uniffi::export]
impl NoteIndex {
    /// Every task in the vault's notes (reads them all: call off the main thread).
    pub fn tasks(&self) -> Vec<TaskItem> {
        let mut out = Vec::new();
        for p in &self.notes {
            let Ok(text) = vault::read(p) else { continue };
            let found = tasks::scan(&text);
            if found.is_empty() {
                continue;
            }
            let name = vault::display_name(p, false);
            let folder = p
                .parent()
                .and_then(|d| d.strip_prefix(&self.root).ok())
                .map(|d| d.to_string_lossy().into_owned())
                .unwrap_or_default();
            for t in found {
                out.push(TaskItem {
                    path: path_string(p.clone()),
                    name: name.clone(),
                    folder: folder.clone(),
                    line: t.line as u32,
                    done: t.done,
                    shown: markdown::render_inline(&t.text).0,
                    raw: t.text,
                    indent: t.indent as u32,
                });
            }
        }
        out
    }
}

/// Ticks or unticks the task on `line` of `path`, if it still reads `raw`.
/// Returns whether it changed.
#[uniffi::export]
pub fn toggle_task(path: String, line: u32, raw: String) -> VResult<bool> {
    let text = vault::read(&path).map_err(describe)?;
    match tasks::toggle(&text, line as usize, &raw) {
        Some(new) => {
            vault::write_note(&path, &new).map_err(describe)?;
            Ok(true)
        }
        None => Ok(false),
    }
}

// ---- Bases: table views ----

use jotdown_core::bases::{self, TableView};

/// A tag and how many notes have it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TagCount {
    pub tag: String,
    pub count: u32,
}

/// One note's row in a table.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct BaseRow {
    pub path: String,
    pub cells: Vec<String>,
    /// The group-by value of the group this row starts, if any.
    pub group: Option<String>,
}

/// A field that can be a column of a table view.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct BaseField {
    pub prop: String,
    pub label: String,
    pub shown: bool,
}

/// The first view of a `.base` file, drawn as a table (card and list views
/// too). `editable` when it is a table view Jotdown can change.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct BaseTable {
    pub columns: Vec<String>,
    pub labels: Vec<String>,
    pub rows: Vec<BaseRow>,
    /// Per column: `"Average: 3"`, or empty.
    pub summaries: Vec<String>,
    pub warnings: Vec<String>,
    pub editable: bool,
    pub tag: String,
    pub sort_prop: Option<String>,
    pub sort_asc: bool,
    /// For the column chooser: shown fields in order, then the rest.
    pub fields: Vec<BaseField>,
    /// For the tag chooser.
    pub tags: Vec<TagCount>,
}

fn tag_list(rows: &[bases::Row]) -> Vec<TagCount> {
    bases::tag_counts(rows).into_iter().map(|(tag, n)| TagCount { tag, count: n as u32 }).collect()
}

/// Every tag in the vault with its note count, by name.
#[uniffi::export]
pub fn vault_tags(vault_dir: String) -> Vec<TagCount> {
    tag_list(&bases::load_rows(Path::new(&vault_dir)))
}

/// Reads `path` and every note of `vault_dir`, and evaluates the first view.
#[uniffi::export]
pub fn base_table(path: String, vault_dir: String) -> VResult<BaseTable> {
    let text = std::fs::read_to_string(&path).map_err(describe)?;
    let base = bases::parse(&text);
    let rows = bases::load_rows(Path::new(&vault_dir));
    let out = base.evaluate(0, &rows);
    let tv = TableView::read(&text);
    let mut table_rows = Vec::new();
    for g in &out.groups {
        for (i, r) in g.rows.iter().enumerate() {
            table_rows.push(BaseRow {
                path: path_string(r.path.clone()),
                cells: r.cells.clone(),
                group: if i == 0 { g.label.clone() } else { None },
            });
        }
    }
    let mut fields = Vec::new();
    let mut tags = Vec::new();
    if let Some(tv) = &tv {
        for c in tv.columns.iter().skip(1) {
            fields.push(BaseField { prop: c.clone(), label: base.label(c), shown: true });
        }
        for f in bases::fields_for_tag(&rows, &tv.tag) {
            if !tv.columns.contains(&f) {
                let label = bases::humanise(f.strip_prefix("note.").unwrap_or(&f));
                fields.push(BaseField { prop: f, label, shown: false });
            }
        }
        tags = tag_list(&rows);
    }
    Ok(BaseTable {
        columns: out.columns,
        labels: out.labels,
        rows: table_rows,
        summaries: out.summaries.into_iter().map(Option::unwrap_or_default).collect(),
        warnings: base.warnings,
        editable: tv.is_some(),
        tag: tv.as_ref().map(|t| t.tag.clone()).unwrap_or_default(),
        sort_prop: tv.as_ref().and_then(|t| t.sort.as_ref().map(|s| s.0.clone())),
        sort_asc: tv.as_ref().and_then(|t| t.sort.as_ref().map(|s| s.1)).unwrap_or(true),
        fields,
        tags,
    })
}

/// A change to a table view.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum TableEdit {
    /// Sort by the column, or reverse its sort.
    SortBy { prop: String },
    Show { prop: String },
    Hide { prop: String },
    /// Move column `index` (counting the name column as 0) by `by` places.
    Move { index: u32, by: i32 },
    /// Show the notes with another tag (the columns start afresh).
    SetTag { tag: String },
}

/// Applies `edit` to the table view in `path` and saves it.
#[uniffi::export]
pub fn edit_table_view(path: String, vault_dir: String, edit: TableEdit) -> VResult<()> {
    let text = std::fs::read_to_string(&path).map_err(describe)?;
    let Some(mut tv) = TableView::read(&text) else {
        return Err(VaultError::Io("This view can't be edited in Jotdown".into()));
    };
    match edit {
        TableEdit::SortBy { prop } => tv.sort_by(&prop),
        TableEdit::Show { prop } => tv.add_column(&prop),
        TableEdit::Hide { prop } => tv.remove_column(&prop),
        TableEdit::Move { index, by } => tv.move_column(index as usize, by as isize),
        TableEdit::SetTag { tag } => {
            let rows = bases::load_rows(Path::new(&vault_dir));
            let keep = tv.sort.clone().filter(|(p, _)| p == "file.name");
            tv = TableView::new(&tag, &rows);
            tv.sort = keep;
        }
    }
    vault::write_atomic(&path, &tv.write()).map_err(describe)
}

/// Makes `name.base` in `dir`: a table of the notes tagged `tag`, their
/// fields as columns. Returns its path.
#[uniffi::export]
pub fn create_table_view(dir: String, vault_dir: String, name: String, tag: String) -> VResult<String> {
    let rows = bases::load_rows(Path::new(&vault_dir));
    let text = TableView::new(&tag, &rows).write();
    Ok(path_string(vault::create_base(Path::new(&dir), &name, &text).map_err(describe)?))
}

/// `body_type` → `Body Type`.
#[uniffi::export]
pub fn humanise(field: String) -> String {
    bases::humanise(&field)
}

#[cfg(test)]
mod table_view_tests {
    use super::*;

    #[test]
    fn makes_edits_and_reads_table_views() {
        let root = std::env::temp_dir().join(format!("jotdown-ffi-tv-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("Rio.md"), "---\ntags: [vehicle]\nmake: Kia\nbody_type: Hatch\n---\n").unwrap();
        std::fs::write(root.join("Golf.md"), "---\ntags: [vehicle]\nmake: VW\n---\n").unwrap();
        let r = root.to_string_lossy().to_string();
        assert_eq!(vault_tags(r.clone()), [TagCount { tag: "vehicle".into(), count: 2 }]);
        let p = create_table_view(r.clone(), r.clone(), "Cars".into(), "vehicle".into()).unwrap();
        assert!(p.ends_with("Cars.base"));
        edit_table_view(p.clone(), r.clone(), TableEdit::SortBy { prop: "note.make".into() }).unwrap();
        edit_table_view(p.clone(), r.clone(), TableEdit::SortBy { prop: "note.make".into() }).unwrap();
        edit_table_view(p.clone(), r.clone(), TableEdit::Hide { prop: "note.body_type".into() }).unwrap();
        let t = base_table(p, r).unwrap();
        assert!(t.editable);
        assert_eq!(t.labels, ["Name", "Make"]);
        assert_eq!(t.rows.iter().map(|r| r.cells[1].as_str()).collect::<Vec<_>>(), ["VW", "Kia"]);
        assert_eq!((t.sort_prop.as_deref(), t.sort_asc), (Some("note.make"), false));
        assert_eq!(t.fields.iter().map(|f| (f.label.as_str(), f.shown)).collect::<Vec<_>>(), [("Make", true), ("Body Type", false)]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
