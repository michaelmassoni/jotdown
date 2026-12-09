//! Spellchecking with Hunspell dictionaries (via `spellbook`, pure Rust).
//!
//! `candidate_words` finds the words worth checking on a line of markdown
//! prose: it leaves out URLs, emails, paths and file names, wikilink
//! targets, inline code, words with digits, ALL-CAPS acronyms and
//! mixedCase identifiers. Frontends also skip what their styling marks as
//! code, frontmatter or hidden syntax.

use std::ops::Range;
use std::path::{Path, PathBuf};

use spellbook::Dictionary;

pub struct Speller {
    dict: Dictionary,
    lang: String,
}

/// Words every dictionary accepts: the app's own vocabulary (they appear
/// in the welcome note).
pub const BUILT_IN_WORDS: &[&str] = &[
    "Jotdown", "Nextcloud", "OpenCloud", "ownCloud", "Syncthing", "frontmatter", "Obsidian",
    "SilverBullet", "Logseq", "Joplin", "wikilink", "wikilinks", "markdown", "jotdown", "Ctrl",
    "Alt",
];

impl Speller {
    /// Load a dictionary from the text of its `.aff` and `.dic` files.
    pub fn new(lang: &str, aff: &str, dic: &str) -> Result<Speller, String> {
        let dict = Dictionary::new(aff, dic).map_err(|e| e.to_string())?;
        Ok(Speller {
            dict,
            lang: lang.to_string(),
        })
    }

    /// Load `<lang>.aff` / `<lang>.dic` from the first data dir that has them
    /// (see `find_dictionary`), plus `BUILT_IN_WORDS` and the user's own words.
    pub fn load(data_dirs: &[PathBuf], locale: Option<&str>, own_words: &[String]) -> Option<Speller> {
        let (lang, aff, dic) = find_dictionary(data_dirs, &wanted_languages(locale))?;
        let aff = std::fs::read_to_string(aff).ok()?;
        let dic = std::fs::read_to_string(dic).ok()?;
        let mut s = Speller::new(&lang, &aff, &dic).ok()?;
        for w in BUILT_IN_WORDS.iter().copied().chain(own_words.iter().map(String::as_str)) {
            s.add_word(w);
        }
        Some(s)
    }

    pub fn lang(&self) -> &str {
        &self.lang
    }

    pub fn check(&self, word: &str) -> bool {
        // Curly apostrophes are common in notes; dictionaries use '.
        if word.contains('\u{2019}') {
            return self.dict.check(&word.replace('\u{2019}', "'"));
        }
        self.dict.check(word)
    }

    /// Up to `max` suggestions for a misspelled word.
    pub fn suggest(&self, word: &str, max: usize) -> Vec<String> {
        let mut out = Vec::new();
        self.dict.suggest(&word.replace('\u{2019}', "'"), &mut out);
        out.truncate(max);
        out
    }

    /// Accept `word` from now on (the user's own dictionary).
    pub fn add_word(&mut self, word: &str) {
        let _ = self.dict.add(word.trim());
    }
}

/// Dictionary names to try for a locale like `en_AU.UTF-8`: the exact
/// language, then any dictionary of the same language, then en_US.
pub fn wanted_languages(locale: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(l) = locale {
        let l = l.split(['.', '@']).next().unwrap_or("");
        if !l.is_empty() && l != "C" && l != "POSIX" {
            out.push(l.to_string());
            if let Some((base, _)) = l.split_once('_') {
                out.push(format!("{base}_*"));
            } else {
                out.push(format!("{l}_*"));
            }
        }
    }
    out.push("en_US".into());
    out.push("en_*".into());
    out
}

/// Find `<name>.aff` + `.dic` under `<dir>/hunspell` or `<dir>/myspell` for
/// the first name in `wanted` that exists (`xx_*` matches any `xx_YY`).
pub fn find_dictionary(dirs: &[PathBuf], wanted: &[String]) -> Option<(String, PathBuf, PathBuf)> {
    let roots: Vec<PathBuf> = dirs
        .iter()
        .flat_map(|d| [d.join("hunspell"), d.join("myspell"), d.join("myspell/dicts")])
        .filter(|d| d.is_dir())
        .collect();
    for name in wanted {
        for root in &roots {
            let found = match name.strip_suffix('*') {
                Some(prefix) => first_with_prefix(root, prefix),
                None => Some(name.clone()),
            };
            let Some(found) = found else { continue };
            let (aff, dic) = (root.join(format!("{found}.aff")), root.join(format!("{found}.dic")));
            if aff.is_file() && dic.is_file() {
                return Some((found, aff, dic));
            }
        }
    }
    None
}

/// Every dictionary (by name, e.g. `en_AU`) found under `dirs`, sorted.
pub fn list_dictionaries(dirs: &[PathBuf]) -> Vec<String> {
    let mut out: Vec<String> = dirs
        .iter()
        .flat_map(|d| [d.join("hunspell"), d.join("myspell"), d.join("myspell/dicts")])
        .filter_map(|d| std::fs::read_dir(&d).ok().map(|rd| (d, rd)))
        .flat_map(|(d, rd)| {
            rd.flatten()
                .filter_map(|e| {
                    let n = e.file_name().to_string_lossy().into_owned();
                    let name = n.strip_suffix(".dic")?.to_string();
                    d.join(format!("{name}.aff")).is_file().then_some(name)
                })
                .collect::<Vec<_>>()
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

fn first_with_prefix(dir: &Path, prefix: &str) -> Option<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.strip_suffix(".dic").map(str::to_string)
        })
        .filter(|n| n.starts_with(prefix))
        .collect();
    names.sort();
    names.into_iter().next()
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric()
}

fn is_apostrophe(c: char) -> bool {
    c == '\'' || c == '\u{2019}'
}

/// Byte ranges of the words on `line` worth spellchecking.
pub fn candidate_words(line: &str) -> Vec<Range<usize>> {
    // Regions to leave alone: `code`, [[wikilink targets]], and chunks
    // (whitespace-separated) that look like URLs, emails, paths or files.
    let mut skip: Vec<Range<usize>> = Vec::new();
    let mut i = 0;
    while let Some(p) = line[i..].find('`').map(|p| p + i) {
        let ticks = line[p..].bytes().take_while(|&b| b == b'`').count();
        let fence = &line[p..p + ticks];
        match line[p + ticks..].find(fence) {
            Some(q) => {
                skip.push(p..p + ticks + q + ticks);
                i = p + ticks + q + ticks;
            }
            None => break,
        }
    }
    let mut i = 0;
    while let Some(p) = line[i..].find("[[").map(|p| p + i) {
        match line[p..].find("]]") {
            Some(q) => {
                skip.push(p..p + q + 2);
                i = p + q + 2;
            }
            None => break,
        }
    }
    let mut start = None;
    for (j, c) in line.char_indices().chain([(line.len(), ' ')]) {
        match (c.is_whitespace(), start) {
            (false, None) => start = Some(j),
            (true, Some(s)) => {
                let chunk = line[s..j].trim_end_matches(|c: char| ".,;:!?)]}\"'\u{2019}*_".contains(c));
                let inner_dot_or_slash = chunk.char_indices().any(|(k, c)| {
                    matches!(c, '.' | '/' | '\\')
                        && chunk[..k].chars().next_back().is_some_and(is_word_char)
                        && chunk[k + 1..].chars().next().is_some_and(is_word_char)
                });
                if chunk.contains("://")
                    || chunk.starts_with("www.")
                    || chunk.contains('@')
                    || inner_dot_or_slash
                    || chunk.starts_with('#') && chunk.len() > 1 && !chunk[1..].starts_with('#')
                {
                    skip.push(s..j);
                }
                start = None;
            }
            _ => {}
        }
    }

    let mut out = Vec::new();
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let mut k = 0;
    while k < chars.len() {
        if !is_word_char(chars[k].1) {
            k += 1;
            continue;
        }
        let s = k;
        while k < chars.len()
            && (is_word_char(chars[k].1)
                || (is_apostrophe(chars[k].1)
                    && k + 1 < chars.len()
                    && chars[k + 1].1.is_alphabetic()
                    && k > s))
        {
            k += 1;
        }
        let a = chars[s].0;
        let z = chars.get(k).map_or(line.len(), |c| c.0);
        let w = &line[a..z];
        let skipped = skip.iter().any(|r| r.start <= a && z <= r.end)
            || w.chars().any(|c| c.is_numeric())
            || w.chars().count() < 2
            || w.chars().skip(1).any(|c| c.is_uppercase());
        if !skipped {
            out.push(a..z);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // A tiny Hunspell dictionary: "cat"/"cats" (via an S suffix), "dog",
    // "don't", "Paris".
    const AFF: &str = "SET UTF-8\nTRY esianrtolcdugmphbyfvkwzESIANRTOLCDUGMPHBYFVKWZ'\nSFX S Y 1\nSFX S 0 s .\n";
    const DIC: &str = "5\ncat/S\ndog\ndon't\nParis\nthe\n";

    fn speller() -> Speller {
        Speller::new("xx", AFF, DIC).unwrap()
    }

    fn words(line: &str) -> Vec<&str> {
        candidate_words(line).into_iter().map(|r| &line[r]).collect()
    }

    #[test]
    fn checks_and_suggests() {
        let mut s = speller();
        assert!(s.check("cats"));
        assert!(s.check("don't"));
        assert!(s.check("don\u{2019}t"), "curly apostrophe");
        assert!(!s.check("dgo"));
        assert!(s.suggest("dgo", 5).contains(&"dog".to_string()));
        assert!(!s.check("jotdown"));
        s.add_word("jotdown");
        assert!(s.check("jotdown"));
    }

    #[test]
    fn candidate_words_skip_non_prose() {
        assert_eq!(words("The cat's dog, don’t (Paris)."), ["The", "cat's", "dog", "don’t", "Paris"]);
        assert_eq!(
            words("see https://x.org/a and www.y.com, mail a@b.c or notes/todo.md here"),
            ["see", "and", "mail", "or", "here"]
        );
        assert_eq!(words("run `cargo tset` now"), ["run", "now"]);
        assert_eq!(words("link [[Some Nmae]] ok"), ["link", "ok"]);
        assert_eq!(words("NASA and iPhone vs camelCase x2 a #tag"), ["and", "vs"]);
        assert_eq!(words("# Heading words"), ["Heading", "words"]);
    }

    #[test]
    fn finds_dictionaries() {
        let root = std::env::temp_dir().join(format!("jotdown-dict-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("a/hunspell")).unwrap();
        for n in ["en_GB", "en_US", "de_DE"] {
            std::fs::write(root.join(format!("a/hunspell/{n}.aff")), AFF).unwrap();
            std::fs::write(root.join(format!("a/hunspell/{n}.dic")), DIC).unwrap();
        }
        let dirs = [root.join("missing"), root.join("a")];
        let find = |loc: &str| find_dictionary(&dirs, &wanted_languages(Some(loc))).map(|f| f.0);
        assert_eq!(find("en_AU.UTF-8").as_deref(), Some("en_GB"), "same language");
        assert_eq!(find("de_DE.UTF-8").as_deref(), Some("de_DE"));
        assert_eq!(find("fr_FR").as_deref(), Some("en_US"), "fallback");
        assert_eq!(find("C").as_deref(), Some("en_US"));
        assert_eq!(list_dictionaries(&dirs), ["de_DE", "en_GB", "en_US"]);
        let s = Speller::load(&dirs, Some("en_US.UTF-8"), &["zork".into()]).unwrap();
        assert_eq!(s.lang(), "en_US");
        assert!(s.check("zork"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
