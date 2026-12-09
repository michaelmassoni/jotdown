//! Two-way sync planning for a folder mirrored from a WebDAV server (the
//! Android app's OpenCloud sync).
//!
//! This module decides; it does no networking. The caller lists the server,
//! scans the local folder ([`scan_local`]), asks [`plan`] what to do, carries
//! out the actions (HTTP and file moves), and records each result in the
//! [`State`]: what both sides looked like after the last successful sync of
//! each file. A side "changed" when it differs from that record: the server
//! by etag, the phone by size and content hash.
//!
//! Rules (nothing is ever lost):
//! - changed on one side only: copy it to the other side;
//! - changed on both: the phone's version is renamed to a conflict copy and
//!   uploaded, and the server's version is downloaded under the real name;
//! - deleted on one side and unchanged on the other: delete it there (on the
//!   phone that means `.trash`; on the server, only if the etag still matches);
//! - deleted on one side but changed on the other: the changed one wins.
//!
//! Paths are relative to the synced folder, `/`-separated, with no leading
//! or trailing slash. Hidden names (`.x`), sync temp files and `.trash` are
//! never synced.

use crate::vault;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::Path;
use std::time::UNIX_EPOCH;

/// FNV-1a, 64-bit: stable across builds (unlike `DefaultHasher`), so hashes
/// stored in the state file stay comparable.
pub fn content_hash(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// What a file looked like on both sides after it last synced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Base {
    pub etag: String,
    pub size: u64,
    /// Local modification time, ms since the epoch.
    pub mtime: i64,
    pub hash: u64,
}

/// The record of the last sync: files, and folders with their etags.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    pub files: BTreeMap<String, Base>,
    pub dirs: BTreeMap<String, String>,
}

impl State {
    /// Reads the state file; a missing file is an empty state (first sync).
    pub fn load(path: &Path) -> io::Result<State> {
        let f = match fs::File::open(path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(State::default()),
            Err(e) => return Err(e),
        };
        let mut s = State::default();
        for line in io::BufReader::new(f).lines() {
            let line = line?;
            let cols: Vec<&str> = line.split('\t').collect();
            match cols.as_slice() {
                ["f", path, etag, size, mtime, hash] => {
                    let (Ok(size), Ok(mtime), Ok(hash)) = (size.parse(), mtime.parse(), u64::from_str_radix(hash, 16)) else {
                        continue;
                    };
                    s.files.insert(path.to_string(), Base { etag: etag.to_string(), size, mtime, hash });
                }
                ["d", path, etag] => {
                    s.dirs.insert(path.to_string(), etag.to_string());
                }
                _ => {}
            }
        }
        Ok(s)
    }

    /// Writes the state file atomically.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let mut out = Vec::new();
        for (p, b) in &self.files {
            writeln!(out, "f\t{p}\t{}\t{}\t{}\t{:x}", b.etag, b.size, b.mtime, b.hash)?;
        }
        for (p, e) in &self.dirs {
            writeln!(out, "d\t{p}\t{e}")?;
        }
        vault::write_atomic_bytes(path, &out)
    }
}

/// A local file as scanned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalFile {
    pub size: u64,
    pub mtime: i64,
    pub hash: u64,
}

/// The local folder: files and folders by relative path.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalScan {
    pub files: BTreeMap<String, LocalFile>,
    pub dirs: BTreeSet<String>,
}

/// Whether a name is left out of sync: hidden, a sync temp file, or a
/// name the state file can't hold.
pub fn is_excluded(name: &str) -> bool {
    name.starts_with('.') || name.contains(['\t', '\n', '\r']) || vault::is_temp(Path::new(name))
}

fn mtime_ms(meta: &fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64)
}

/// Scans `root`. A file's hash is reused from `state` when its size and
/// mtime are unchanged, so only changed files are read.
pub fn scan_local(root: &Path, state: &State) -> io::Result<LocalScan> {
    let mut scan = LocalScan::default();
    let mut stack = vec![String::new()];
    while let Some(rel) = stack.pop() {
        let dir = if rel.is_empty() { root.to_path_buf() } else { root.join(&rel) };
        for e in fs::read_dir(&dir)? {
            let Ok(e) = e else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            if is_excluded(&name) {
                continue;
            }
            let path = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            let Ok(meta) = fs::metadata(e.path()) else { continue };
            if meta.is_dir() {
                scan.dirs.insert(path.clone());
                stack.push(path);
            } else if meta.is_file() {
                let (size, mtime) = (meta.len(), mtime_ms(&meta));
                let hash = match state.files.get(&path) {
                    Some(b) if b.size == size && b.mtime == mtime => b.hash,
                    _ => match fs::read(e.path()) {
                        Ok(bytes) => content_hash(&bytes),
                        Err(_) => continue, // unreadable right now: try next time
                    },
                };
                scan.files.insert(path, LocalFile { size, mtime, hash });
            }
        }
    }
    Ok(scan)
}

/// One entry of the server listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteEntry {
    pub path: String,
    pub is_dir: bool,
    pub etag: String,
    pub size: u64,
    /// For folders: false when the caller didn't list it because its etag
    /// matched the state's (nothing inside changed), so its contents are
    /// taken from the state. An unlisted folder with an empty path is the
    /// synced folder itself: nothing on the server changed at all.
    pub listed: bool,
}

/// One step for the caller to carry out, in the order given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    MkdirRemote { path: String },
    MkdirLocal { path: String },
    /// Conflict: move the local file aside before the server's version comes down.
    RenameLocal { from: String, to: String },
    /// `PUT`; `if_match` is the etag the server must still have, or `None`
    /// for a new file (`If-None-Match: *`).
    Upload { path: String, if_match: Option<String> },
    /// `GET`. The local file must still be as scanned (`expect`), or absent
    /// for `None`; otherwise skip it (the next sync sorts it out).
    Download { path: String, expect: Option<(u64, i64)> },
    /// Both sides have a file with no record (e.g. state lost): download and
    /// compare; equal means record it, different means handle as a conflict
    /// (`copy` is the conflict copy's name).
    Adopt { path: String, copy: String },
    DeleteRemote { path: String, if_match: String },
    /// A note renamed or moved on the phone: `MOVE` it on the server (keeping
    /// its history) instead of deleting it and uploading it again.
    MoveRemote { from: String, to: String, if_match: String },
    /// Move to `.trash` in the local folder.
    DeleteLocal { path: String, expect: (u64, i64) },
    /// Delete the server folder if it's empty (the caller checks).
    RmdirRemote { path: String },
    /// Remove the local folder if it's empty (the caller checks).
    RmdirLocal { path: String },
    /// Gone on both sides: drop the record.
    ForgetFile { path: String },
    ForgetDir { path: String },
}

fn parent_of(path: &str) -> Option<&str> {
    path.rfind('/').map(|i| &path[..i])
}

fn is_under(path: &str, dir: &str) -> bool {
    path.len() > dir.len() && path.starts_with(dir) && path.as_bytes()[dir.len()] == b'/'
}

/// `Name (conflict <label>).ext` beside `path`, not clashing with `taken`.
pub fn conflict_name(path: &str, label: &str, taken: &dyn Fn(&str) -> bool) -> String {
    let (dir, file) = match path.rfind('/') {
        Some(i) => (&path[..=i], &path[i + 1..]),
        None => ("", path),
    };
    let (stem, ext) = match file.rfind('.') {
        Some(i) if i > 0 => (&file[..i], &file[i..]),
        _ => (file, ""),
    };
    let mut n = 1;
    loop {
        let suffix = if n == 1 { String::new() } else { format!(" {n}") };
        let candidate = format!("{dir}{stem} (conflict {label}{suffix}){ext}");
        if !taken(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

/// Decides what to do. `remote` is the server listing below the synced
/// folder (see [`RemoteEntry::listed`]); `label` names conflict copies
/// (e.g. `2026-12-09 1630`).
pub fn plan(local: &LocalScan, remote: &[RemoteEntry], state: &State, label: &str) -> Vec<Action> {
    // The full server picture: listed entries, plus unlisted folders'
    // contents from the state.
    let mut r_files: BTreeMap<String, (String, u64)> = BTreeMap::new();
    let mut r_dirs: BTreeSet<String> = BTreeSet::new();
    let unlisted: Vec<&str> = remote.iter().filter(|e| e.is_dir && !e.listed).map(|e| e.path.as_str()).collect();
    for e in remote {
        let name = e.path.rsplit('/').next().unwrap_or(&e.path);
        if e.path.is_empty() || is_excluded(name) || e.path.split('/').any(is_excluded) {
            continue;
        }
        if e.is_dir {
            r_dirs.insert(e.path.clone());
        } else {
            r_files.insert(e.path.clone(), (e.etag.clone(), e.size));
        }
    }
    for dir in &unlisted {
        for (p, b) in state.files.iter().filter(|(p, _)| dir.is_empty() || is_under(p, dir)) {
            r_files.entry(p.clone()).or_insert_with(|| (b.etag.clone(), b.size));
        }
        for p in state.dirs.keys().filter(|p| dir.is_empty() || is_under(p, dir)) {
            r_dirs.insert(p.clone());
        }
    }

    let taken = |p: &str| local.files.contains_key(p) || r_files.contains_key(p) || state.files.contains_key(p);

    let mut mkdir_remote = BTreeSet::new();
    let mut mkdir_local = BTreeSet::new();
    let mut renames = Vec::new();
    let mut uploads = Vec::new();
    let mut downloads = Vec::new();
    let mut adopts = Vec::new();
    let mut del_remote = Vec::new();
    let mut del_local = Vec::new();
    let mut forget = Vec::new();

    let ensure_remote_parents = |path: &str, set: &mut BTreeSet<String>| {
        let mut p = parent_of(path);
        while let Some(d) = p {
            if !r_dirs.contains(d) {
                set.insert(d.to_string());
            }
            p = parent_of(d);
        }
    };
    let ensure_local_parents = |path: &str, set: &mut BTreeSet<String>| {
        let mut p = parent_of(path);
        while let Some(d) = p {
            if !local.dirs.contains(d) {
                set.insert(d.to_string());
            }
            p = parent_of(d);
        }
    };

    let paths: BTreeSet<&String> = local.files.keys().chain(r_files.keys()).chain(state.files.keys()).collect();
    for path in paths {
        let l = local.files.get(path);
        let r = r_files.get(path);
        let b = state.files.get(path);
        let l_changed = match (l, b) {
            (Some(l), Some(b)) => l.size != b.size || l.hash != b.hash,
            _ => false,
        };
        let r_changed = match (r, b) {
            (Some((etag, _)), Some(b)) => *etag != b.etag,
            _ => false,
        };
        match (l, r, b) {
            (None, None, None) => {}
            (None, None, Some(_)) => forget.push(Action::ForgetFile { path: path.clone() }),
            (Some(_), None, None) => {
                ensure_remote_parents(path, &mut mkdir_remote);
                uploads.push(Action::Upload { path: path.clone(), if_match: None });
            }
            (None, Some(_), None) => {
                ensure_local_parents(path, &mut mkdir_local);
                downloads.push(Action::Download { path: path.clone(), expect: None });
            }
            (Some(_), Some(_), None) => adopts.push(Action::Adopt {
                path: path.clone(),
                copy: conflict_name(path, label, &taken),
            }),
            (Some(l), Some((etag, _)), Some(_)) => match (l_changed, r_changed) {
                (false, false) => {}
                (true, false) => uploads.push(Action::Upload { path: path.clone(), if_match: Some(etag.clone()) }),
                (false, true) => downloads.push(Action::Download { path: path.clone(), expect: Some((l.size, l.mtime)) }),
                (true, true) => {
                    let copy = conflict_name(path, label, &taken);
                    renames.push(Action::RenameLocal { from: path.clone(), to: copy.clone() });
                    uploads.push(Action::Upload { path: copy, if_match: None });
                    downloads.push(Action::Download { path: path.clone(), expect: None });
                }
            },
            // Deleted on the phone.
            (None, Some((etag, _)), Some(_)) => {
                if r_changed {
                    ensure_local_parents(path, &mut mkdir_local);
                    downloads.push(Action::Download { path: path.clone(), expect: None });
                } else {
                    del_remote.push(Action::DeleteRemote { path: path.clone(), if_match: etag.clone() });
                }
            }
            // Deleted on the server.
            (Some(l), None, Some(_)) => {
                if l_changed {
                    ensure_remote_parents(path, &mut mkdir_remote);
                    uploads.push(Action::Upload { path: path.clone(), if_match: None });
                } else {
                    del_local.push(Action::DeleteLocal { path: path.clone(), expect: (l.size, l.mtime) });
                }
            }
        }
    }

    // Folders: new ones are created on the other side; a folder deleted on
    // one side is removed on the other once it's empty (the caller checks,
    // so anything still inside keeps it).
    let mut rmdir_remote = Vec::new();
    let mut rmdir_local = Vec::new();
    let mut forget_dirs = Vec::new();
    let dirs: BTreeSet<&String> = local.dirs.iter().chain(r_dirs.iter()).chain(state.dirs.keys()).collect();
    for d in dirs {
        let (l, r, b) = (local.dirs.contains(d), r_dirs.contains(d), state.dirs.contains_key(d));
        match (l, r, b) {
            (true, false, false) => {
                mkdir_remote.insert(d.clone());
            }
            (false, true, false) => {
                mkdir_local.insert(d.clone());
            }
            (false, true, true) => rmdir_remote.push(Action::RmdirRemote { path: d.clone() }),
            (true, false, true) => rmdir_local.push(Action::RmdirLocal { path: d.clone() }),
            (false, false, true) => forget_dirs.push(Action::ForgetDir { path: d.clone() }),
            _ => {}
        }
    }
    // A folder that something is being written into can't be removed.
    let writes_into = |d: &str, acts: &[Action]| {
        acts.iter().any(|a| match a {
            Action::Upload { path, .. } | Action::Download { path, .. } => is_under(path, d),
            _ => false,
        })
    };
    rmdir_remote.retain(|a| {
        let Action::RmdirRemote { path } = a else { return true };
        // Deleted on the phone, but a changed file inside is coming back down.
        if writes_into(path, &downloads) {
            mkdir_local.insert(path.clone());
            false
        } else {
            true
        }
    });
    rmdir_local.retain(|a| {
        let Action::RmdirLocal { path } = a else { return true };
        // Deleted on the server, but a changed file inside is going back up.
        if writes_into(path, &uploads) {
            mkdir_remote.insert(path.clone());
            false
        } else {
            true
        }
    });
    // Deepest first, so children go before parents.
    let deepest_first = |a: &Action| match a {
        Action::RmdirRemote { path } | Action::RmdirLocal { path } => std::cmp::Reverse(path.matches('/').count()),
        _ => std::cmp::Reverse(0),
    };
    rmdir_remote.sort_by_key(deepest_first);
    rmdir_local.sort_by_key(deepest_first);

    // Renames on the phone: a file deleted here whose exact content (size and
    // hash on record) is new elsewhere here becomes one MOVE.
    let mut moves = Vec::new();
    del_remote.retain(|d| {
        let Action::DeleteRemote { path, if_match } = d else { return true };
        let Some(b) = state.files.get(path) else { return true };
        let found = uploads.iter().position(|u| {
            matches!(u, Action::Upload { path: to, if_match: None }
                if local.files.get(to).is_some_and(|l| l.size == b.size && l.hash == b.hash))
        });
        match found {
            Some(i) => {
                let Action::Upload { path: to, .. } = uploads.remove(i) else { unreachable!() };
                moves.push(Action::MoveRemote { from: path.clone(), to, if_match: if_match.clone() });
                false
            }
            None => true,
        }
    });

    // Parents before children (BTreeSet order puts "a" before "a/b").
    let mut out: Vec<Action> = mkdir_remote.into_iter().map(|path| Action::MkdirRemote { path }).collect();
    out.extend(mkdir_local.into_iter().map(|path| Action::MkdirLocal { path }));
    out.extend(renames);
    out.extend(moves);
    out.extend(uploads);
    out.extend(downloads);
    out.extend(adopts);
    out.extend(del_remote);
    out.extend(del_local);
    out.extend(rmdir_remote);
    out.extend(rmdir_local);
    out.extend(forget);
    out.extend(forget_dirs);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base(etag: &str, l: &LocalFile) -> Base {
        Base { etag: etag.into(), size: l.size, mtime: l.mtime, hash: l.hash }
    }
    fn lf(text: &str, mtime: i64) -> LocalFile {
        LocalFile { size: text.len() as u64, mtime, hash: content_hash(text.as_bytes()) }
    }
    fn rf(path: &str, etag: &str) -> RemoteEntry {
        RemoteEntry { path: path.into(), is_dir: false, etag: etag.into(), size: 1, listed: true }
    }
    fn rd(path: &str, etag: &str, listed: bool) -> RemoteEntry {
        RemoteEntry { path: path.into(), is_dir: true, etag: etag.into(), size: 0, listed }
    }

    /// A synced state where `a.md` and `d/b.md` are on both sides.
    fn synced() -> (LocalScan, Vec<RemoteEntry>, State) {
        let mut local = LocalScan::default();
        local.files.insert("a.md".into(), lf("a", 1));
        local.files.insert("d/b.md".into(), lf("b", 1));
        local.dirs.insert("d".into());
        let remote = vec![rf("a.md", "e1"), rd("d", "D1", true), rf("d/b.md", "e2")];
        let mut state = State::default();
        state.files.insert("a.md".into(), base("e1", &local.files["a.md"]));
        state.files.insert("d/b.md".into(), base("e2", &local.files["d/b.md"]));
        state.dirs.insert("d".into(), "D1".into());
        (local, remote, state)
    }

    #[test]
    fn in_sync_does_nothing() {
        let (l, r, s) = synced();
        assert_eq!(plan(&l, &r, &s, "x"), []);
    }

    #[test]
    fn first_sync_downloads_into_empty_folder() {
        let (_, r, _) = synced();
        let acts = plan(&LocalScan::default(), &r, &State::default(), "x");
        assert_eq!(
            acts,
            [
                Action::MkdirLocal { path: "d".into() },
                Action::Download { path: "a.md".into(), expect: None },
                Action::Download { path: "d/b.md".into(), expect: None },
            ]
        );
    }

    #[test]
    fn local_edit_uploads_with_if_match() {
        let (mut l, r, s) = synced();
        l.files.insert("a.md".into(), lf("a2", 5));
        assert_eq!(plan(&l, &r, &s, "x"), [Action::Upload { path: "a.md".into(), if_match: Some("e1".into()) }]);
    }

    #[test]
    fn touch_without_content_change_is_not_an_edit() {
        let (mut l, r, s) = synced();
        l.files.get_mut("a.md").unwrap().mtime = 99;
        assert_eq!(plan(&l, &r, &s, "x"), []);
    }

    #[test]
    fn remote_edit_downloads_expecting_local_unchanged() {
        let (l, mut r, s) = synced();
        r[0].etag = "e1b".into();
        assert_eq!(plan(&l, &r, &s, "x"), [Action::Download { path: "a.md".into(), expect: Some((1, 1)) }]);
    }

    #[test]
    fn both_edited_keeps_both() {
        let (mut l, mut r, s) = synced();
        l.files.insert("d/b.md".into(), lf("mine", 5));
        r[2].etag = "e2b".into();
        assert_eq!(
            plan(&l, &r, &s, "2026-12-09 1630"),
            [
                Action::RenameLocal { from: "d/b.md".into(), to: "d/b (conflict 2026-12-09 1630).md".into() },
                Action::Upload { path: "d/b (conflict 2026-12-09 1630).md".into(), if_match: None },
                Action::Download { path: "d/b.md".into(), expect: None },
            ]
        );
    }

    #[test]
    fn deletes_propagate_only_when_other_side_unchanged() {
        let (mut l, mut r, s) = synced();
        l.files.remove("a.md");
        r.retain(|e| e.path != "d/b.md");
        assert_eq!(
            plan(&l, &r, &s, "x"),
            [
                Action::DeleteRemote { path: "a.md".into(), if_match: "e1".into() },
                Action::DeleteLocal { path: "d/b.md".into(), expect: (1, 1) },
            ]
        );
        // Deleted here but edited there: it comes back.
        let (mut l, mut r, s) = synced();
        l.files.remove("a.md");
        r[0].etag = "new".into();
        assert_eq!(plan(&l, &r, &s, "x"), [Action::Download { path: "a.md".into(), expect: None }]);
        // Deleted there but edited here: it goes back up.
        let (mut l, mut r, s) = synced();
        r.retain(|e| e.path != "a.md");
        l.files.insert("a.md".into(), lf("edited", 3));
        assert_eq!(plan(&l, &r, &s, "x"), [Action::Upload { path: "a.md".into(), if_match: None }]);
    }

    #[test]
    fn new_local_file_in_new_folder_makes_remote_folders_first() {
        let (mut l, r, s) = synced();
        l.dirs.insert("n".into());
        l.dirs.insert("n/m".into());
        l.files.insert("n/m/c.md".into(), lf("c", 2));
        assert_eq!(
            plan(&l, &r, &s, "x"),
            [
                Action::MkdirRemote { path: "n".into() },
                Action::MkdirRemote { path: "n/m".into() },
                Action::Upload { path: "n/m/c.md".into(), if_match: None },
            ]
        );
    }

    #[test]
    fn unlisted_folder_counts_as_unchanged() {
        let (l, mut r, s) = synced();
        r.retain(|e| e.path != "d/b.md");
        r[1] = rd("d", "D1", false);
        assert_eq!(plan(&l, &r, &s, "x"), []);
    }

    #[test]
    fn folder_deleted_locally_is_removed_remotely_after_its_files() {
        let (mut l, r, s) = synced();
        l.files.remove("d/b.md");
        l.dirs.remove("d");
        assert_eq!(
            plan(&l, &r, &s, "x"),
            [
                Action::DeleteRemote { path: "d/b.md".into(), if_match: "e2".into() },
                Action::RmdirRemote { path: "d".into() },
            ]
        );
    }

    #[test]
    fn folder_kept_when_a_changed_file_inside_comes_back() {
        let (mut l, mut r, s) = synced();
        l.files.remove("d/b.md");
        l.dirs.remove("d");
        r[2].etag = "changed".into();
        assert_eq!(
            plan(&l, &r, &s, "x"),
            [Action::MkdirLocal { path: "d".into() }, Action::Download { path: "d/b.md".into(), expect: None }]
        );
    }

    #[test]
    fn unchanged_root_means_nothing_changed_on_the_server() {
        let (mut l, _, s) = synced();
        l.files.insert("a.md".into(), lf("edited", 7));
        let root = vec![rd("", "R", false)];
        assert_eq!(plan(&l, &root, &s, "x"), [Action::Upload { path: "a.md".into(), if_match: Some("e1".into()) }]);
    }

    #[test]
    fn hash_is_stable() {
        // Kotlin (opencloud/SyncEngine.kt) computes the same FNV-1a value.
        assert_eq!(content_hash(b"hello"), 0xa430_d846_80aa_bd0b);
    }

    #[test]
    fn renames_on_the_phone_become_moves() {
        let (mut l, r, s) = synced();
        // a.md renamed to "b c.md", d/b.md moved into a new folder.
        let a = l.files.remove("a.md").unwrap();
        l.files.insert("b c.md".into(), a);
        let b = l.files.remove("d/b.md").unwrap();
        l.dirs.insert("e".into());
        l.files.insert("e/b.md".into(), b);
        assert_eq!(
            plan(&l, &r, &s, "x"),
            [
                Action::MkdirRemote { path: "e".into() },
                Action::MoveRemote { from: "a.md".into(), to: "b c.md".into(), if_match: "e1".into() },
                Action::MoveRemote { from: "d/b.md".into(), to: "e/b.md".into(), if_match: "e2".into() },
            ]
        );
        // Edited as well as renamed: delete + upload, as before.
        let (mut l, r, s) = synced();
        l.files.remove("a.md");
        l.files.insert("z.md".into(), lf("different", 9));
        let acts = plan(&l, &r, &s, "x");
        assert!(acts.iter().any(|a| matches!(a, Action::DeleteRemote { .. })));
        assert!(acts.iter().all(|a| !matches!(a, Action::MoveRemote { .. })));
    }

    #[test]
    fn hidden_and_temp_files_are_ignored() {
        let (l, mut r, s) = synced();
        r.push(rf(".obsidian/x.json", "h"));
        r.push(rf("a.md.part", "t"));
        r.push(rd(".trash", "T", true));
        assert_eq!(plan(&l, &r, &s, "x"), []);
    }

    #[test]
    fn same_file_on_both_sides_without_record_is_adopted() {
        let (l, r, _) = synced();
        let acts = plan(&l, &r, &State::default(), "L");
        assert!(acts.contains(&Action::Adopt { path: "a.md".into(), copy: "a (conflict L).md".into() }));
    }

    #[test]
    fn conflict_names_avoid_clashes() {
        let taken = |p: &str| p == "n (conflict L).md";
        assert_eq!(conflict_name("n.md", "L", &taken), "n (conflict L 2).md");
        assert_eq!(conflict_name("dir/README", "L", &|_| false), "dir/README (conflict L)");
    }

    #[test]
    fn state_and_scan_round_trip() {
        let dir = std::env::temp_dir().join(format!("jotdown-sync-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("a.md"), "hello").unwrap();
        fs::write(dir.join("sub/b 😀.md"), "x").unwrap();
        fs::write(dir.join(".hidden.md"), "no").unwrap();
        fs::write(dir.join("c.md.tmp"), "no").unwrap();
        let scan = scan_local(&dir, &State::default()).unwrap();
        assert_eq!(scan.files.keys().collect::<Vec<_>>(), ["a.md", "sub/b 😀.md"]);
        assert_eq!(scan.files["a.md"].hash, content_hash(b"hello"));
        assert!(scan.dirs.contains("sub"));

        let mut s = State::default();
        let a = &scan.files["a.md"];
        s.files.insert("a.md".into(), Base { etag: "\"e\"".into(), size: a.size, mtime: a.mtime, hash: 42 });
        s.dirs.insert("sub".into(), "D".into());
        let file = dir.join(".state");
        s.save(&file).unwrap();
        assert_eq!(State::load(&file).unwrap(), s);
        // Unchanged size and mtime: the stored hash is trusted (no re-read).
        assert_eq!(scan_local(&dir, &s).unwrap().files["a.md"].hash, 42);
        let _ = fs::remove_dir_all(&dir);
    }
}
