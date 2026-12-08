//! The vault: a plain folder of `.md` files, synced by whatever the user likes.
//! Everything here is plain filesystem work; nothing is cached or indexed.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub fn read(path: impl AsRef<Path>) -> io::Result<String> {
    fs::read_to_string(path)
}

/// Write `content` to `path` without ever leaving a half-written note behind:
/// write a temp file in the same directory, fsync it, then rename it over the
/// target (rename is atomic within one filesystem). Sync clients only ever see
/// the old file or the complete new one.
pub fn write_atomic(path: impl AsRef<Path>, content: &str) -> io::Result<()> {
    let path = path.as_ref();
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?;

    // Dot-prefixed so sync clients and our own note list ignore it.
    let tmp = dir.join(format!(".{}.jotdown-tmp", name.to_string_lossy()));
    let result = (|| {
        let mut f = File::create(&tmp)?;
        f.write_all(content.as_bytes())?;
        f.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub is_dir: bool,
}

impl Entry {
    /// Display name: folder name, or note name without `.md`.
    pub fn name(&self) -> String {
        display_name(&self.path, self.is_dir)
    }
}

pub fn display_name(path: &Path, is_dir: bool) -> String {
    let os = if is_dir {
        path.file_name()
    } else {
        path.file_stem()
    };
    os.map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Hidden entries: dotfiles/dirs (incl. `.trash`, temp files, `.obsidian`).
pub fn is_hidden(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with('.'))
}

pub fn is_note(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("md"))
}

/// Sync-client conflict copies (Nextcloud/ownCloud/OpenCloud, Syncthing).
pub fn is_conflict(path: &Path) -> bool {
    let n = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    n.contains("conflicted copy") || n.contains(".sync-conflict-") || n.contains("(conflict")
}

/// One directory level: folders first, then notes, each sorted
/// case-insensitively. Hidden entries and non-markdown files are skipped.
pub fn list_dir(dir: &Path) -> io::Result<Vec<Entry>> {
    list_dir_sorted(dir, Sort::Name)
}

/// How folder listings are ordered. Folders always come first, by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    #[default]
    Name,
    /// Notes most recently modified first.
    Modified,
}

/// `list_dir`, with notes in `sort` order.
pub fn list_dir_sorted(dir: &Path, sort: Sort) -> io::Result<Vec<Entry>> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir)? {
        let Ok(e) = e else { continue };
        let path = e.path();
        if is_hidden(&path) {
            continue;
        }
        // Follow symlinks so linked folders work.
        let meta = fs::metadata(&path).ok();
        let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
        if is_dir || is_note(&path) {
            let mtime = meta.and_then(|m| m.modified().ok());
            out.push((Entry { path, is_dir }, mtime));
        }
    }
    out.sort_by(|(a, am), (b, bm)| {
        let by_name = || {
            a.name()
                .to_lowercase()
                .cmp(&b.name().to_lowercase())
                .then_with(|| a.path.cmp(&b.path))
        };
        b.is_dir.cmp(&a.is_dir).then_with(|| match sort {
            Sort::Modified if !a.is_dir => bm.cmp(am).then_with(by_name),
            _ => by_name(),
        })
    });
    Ok(out.into_iter().map(|(e, _)| e).collect())
}

/// Recursively list every note under `root` (for search / quick switcher).
pub fn all_notes(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = list_dir(&dir) else {
            continue;
        };
        for e in entries {
            if e.is_dir {
                stack.push(e.path);
            } else {
                out.push(e.path);
            }
        }
    }
    out.sort();
    out
}

/// Characters not allowed in names (keeps files portable to Windows/Android).
fn clean_name(name: &str) -> io::Result<String> {
    let cleaned: String = name
        .trim()
        .chars()
        .map(|c| {
            if "/\\:*?\"<>|".contains(c) || c.is_control() {
                '-'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim_start_matches('.').trim().to_string();
    if cleaned.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "name is empty"));
    }
    Ok(cleaned)
}

/// `dir/base.md`, or `dir/base 2.md`, `dir/base 3.md`... whichever is free.
fn unique(dir: &Path, base: &str, ext: &str) -> PathBuf {
    let make = |n: u32| {
        let stem = if n == 1 {
            base.to_string()
        } else {
            format!("{base} {n}")
        };
        dir.join(if ext.is_empty() {
            stem
        } else {
            format!("{stem}.{ext}")
        })
    };
    (1..).map(make).find(|p| !p.exists()).expect("unbounded")
}

/// Create an empty note named `base` (made unique) in `dir`.
pub fn create_note(dir: &Path, base: &str) -> io::Result<PathBuf> {
    let path = unique(dir, &clean_name(base)?, "md");
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    Ok(path)
}

pub fn create_dir(parent: &Path, name: &str) -> io::Result<PathBuf> {
    let path = parent.join(clean_name(name)?);
    fs::create_dir(&path)?;
    Ok(path)
}

/// Rename a note or folder in place. Notes keep their `.md` extension.
/// Refuses to overwrite an existing entry.
pub fn rename(path: &Path, new_name: &str) -> io::Result<PathBuf> {
    let mut name = clean_name(new_name)?;
    if path.is_file() && is_note(path) && !is_note(Path::new(&name)) {
        name.push_str(".md");
    }
    let target = path.with_file_name(name);
    if target == path {
        return Ok(target);
    }
    // Case-only renames on case-insensitive filesystems point at the same file.
    let same_file =
        target.exists() && fs::canonicalize(&target).ok() == fs::canonicalize(path).ok();
    if target.exists() && !same_file {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "a file with that name already exists",
        ));
    }
    fs::rename(path, &target)?;
    Ok(target)
}

/// Move a note or folder into folder `dest_dir`, keeping its name. Refuses
/// to overwrite, or to move a folder into itself.
pub fn move_into(path: &Path, dest_dir: &Path) -> io::Result<PathBuf> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "nothing to move"))?;
    if path.is_dir() && dest_dir.starts_with(path) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a folder can't be moved into itself",
        ));
    }
    let target = dest_dir.join(name);
    if target == path {
        return Ok(target);
    }
    if target.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "something with that name is already there",
        ));
    }
    fs::rename(path, &target)?;
    Ok(target)
}

/// Move a note/folder into `<vault>/.trash/`, keeping its relative path.
/// Nothing is ever deleted.
pub fn trash(vault: &Path, path: &Path) -> io::Result<PathBuf> {
    let rel = path
        .strip_prefix(vault)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path is outside the vault"))?;
    let dest_dir = vault
        .join(".trash")
        .join(rel.parent().unwrap_or(Path::new("")));
    fs::create_dir_all(&dest_dir)?;
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !path.is_dir() && !s.is_empty() => (s.to_string(), e.to_string()),
        _ => (name.clone(), String::new()),
    };
    let dest = unique(&dest_dir, &stem, &ext);
    fs::rename(path, &dest)?;
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn tmpdir() -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "jotdown-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn write_then_read_roundtrip() {
        let d = tmpdir();
        let p = d.join("note.md");
        write_atomic(&p, "# hi\n").unwrap();
        assert_eq!(read(&p).unwrap(), "# hi\n");
        write_atomic(&p, "# changed\n").unwrap();
        assert_eq!(read(&p).unwrap(), "# changed\n");
        // No temp file left behind.
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn failed_write_keeps_original() {
        let d = tmpdir();
        let p = d.join("note.md");
        write_atomic(&p, "original").unwrap();
        assert!(write_atomic(d.join("missing/note.md"), "x").is_err());
        assert_eq!(read(&p).unwrap(), "original");
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn listing_sorts_and_filters() {
        let d = tmpdir();
        fs::create_dir(d.join("zeta")).unwrap();
        fs::create_dir(d.join("Alpha")).unwrap();
        fs::create_dir(d.join(".trash")).unwrap();
        for f in ["b.md", "A.md", "image.png", ".hidden.md", "c.MD"] {
            fs::write(d.join(f), "").unwrap();
        }
        let names: Vec<_> = list_dir(&d).unwrap().iter().map(|e| e.name()).collect();
        assert_eq!(names, ["Alpha", "zeta", "A", "b", "c"]);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn create_unique_rename_trash() {
        let d = tmpdir();
        let a = create_note(&d, "Untitled").unwrap();
        let b = create_note(&d, "Untitled").unwrap();
        assert_eq!(a.file_name().unwrap(), "Untitled.md");
        assert_eq!(b.file_name().unwrap(), "Untitled 2.md");

        let r = rename(&b, "Ideas").unwrap();
        assert_eq!(r.file_name().unwrap(), "Ideas.md");
        assert!(rename(&a, "Ideas").is_err(), "must not overwrite");
        assert!(rename(&a, "  ").is_err());

        let sub = create_dir(&d, "Projects").unwrap();
        let n = create_note(&sub, "plan").unwrap();
        let t = trash(&d, &n).unwrap();
        assert_eq!(t, d.join(".trash/Projects/plan.md"));
        let n2 = create_note(&sub, "plan").unwrap();
        assert_eq!(trash(&d, &n2).unwrap(), d.join(".trash/Projects/plan 2.md"));

        assert_eq!(
            all_notes(&d),
            vec![d.join("Ideas.md"), d.join("Untitled.md")]
        );
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn names_are_cleaned() {
        let d = tmpdir();
        let p = create_note(&d, "a/b:c").unwrap();
        assert_eq!(p.file_name().unwrap(), "a-b-c.md");
        let p = create_note(&d, "..sneaky").unwrap();
        assert_eq!(p.file_name().unwrap(), "sneaky.md");
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn conflict_names() {
        assert!(is_conflict(Path::new(
            "Note (conflicted copy 2026-12-08 101010).md"
        )));
        assert!(is_conflict(Path::new(
            "Note.sync-conflict-20261208-101010-ABC.md"
        )));
        assert!(!is_conflict(Path::new("Conflicts in history.md")));
    }

    #[test]
    fn sorted_listing_and_moves() {
        let d = tmpdir();
        fs::create_dir_all(d.join("b-folder/inner")).unwrap();
        fs::create_dir_all(d.join("a-folder")).unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        for (n, age) in [("Alpha.md", true), ("beta.md", false), ("Gamma.md", true)] {
            let f = fs::File::create(d.join(n)).unwrap();
            if age {
                f.set_modified(old).unwrap();
            }
        }
        let names = |s| -> Vec<String> {
            list_dir_sorted(&d, s).unwrap().iter().map(|e| e.name()).collect()
        };
        assert_eq!(names(Sort::Name), ["a-folder", "b-folder", "Alpha", "beta", "Gamma"]);
        assert_eq!(names(Sort::Modified), ["a-folder", "b-folder", "beta", "Alpha", "Gamma"]);

        let moved = move_into(&d.join("beta.md"), &d.join("a-folder")).unwrap();
        assert_eq!(moved, d.join("a-folder/beta.md"));
        assert!(moved.is_file() && !d.join("beta.md").exists());
        fs::File::create(d.join("beta.md")).unwrap();
        assert!(move_into(&d.join("beta.md"), &d.join("a-folder")).is_err(), "no overwrite");
        assert!(
            move_into(&d.join("b-folder"), &d.join("b-folder/inner")).is_err(),
            "not into itself"
        );
        let f = move_into(&d.join("b-folder"), &d.join("a-folder")).unwrap();
        assert!(f.join("inner").is_dir());
        let _ = fs::remove_dir_all(&d);
    }
}
