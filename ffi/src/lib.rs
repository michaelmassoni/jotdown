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
