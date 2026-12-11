//! Markdown analysis for live preview, shared by every frontend.
//!
//! `analyze(text)` returns styled byte ranges. Frontends map them onto their
//! own text widget (GtkTextTag on Linux, spans on Android). Ranges with
//! `Style::Syntax` are markdown punctuation (`#`, `**`, `` ` ``, `[`, `](url)`,
//! `> `, fences...) that a frontend hides on lines the cursor is not on.
//! Syntax ranges never contain a newline, so hiding them never joins lines.

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag};
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Style {
    Heading(u8),
    Strong,
    Emphasis,
    Strike,
    /// Inline `code`.
    Code,
    /// Fenced code block, fences included.
    CodeBlock,
    Link,
    Image,
    Quote,
    /// Hideable markdown punctuation.
    Syntax,
    /// `[ ]` task marker.
    TaskOpen,
    /// `[x]` task marker.
    TaskDone,
    /// `-`, `*`, `1.` list markers (dimmed, not hidden).
    ListMark,
    Rule,
    Frontmatter,
    /// Frontmatter `---` lines (dimmed).
    FmFence,
    /// Frontmatter `key:`.
    FmKey,
    /// One tag in a frontmatter `tags` value.
    FmTag,
    Table,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub range: Range<usize>,
    pub style: Style,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Heading(u8),
    Strong,
    Emphasis,
    Strike,
    Link,
    Image,
    Quote,
    FencedCode,
    Item,
    Table,
    Frontmatter,
    Other,
}

struct Open {
    kind: Kind,
    range: Range<usize>,
    /// Start of the first child event.
    first: Option<usize>,
    /// End of the last child event seen so far.
    last: usize,
    /// For list items: start of the task marker, if this is a task item.
    task: Option<usize>,
}

fn options() -> Options {
    // Frontmatter is detected by `frontmatter_len` instead of pulldown's
    // metadata blocks, which also match `---` blocks mid-document.
    Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_TABLES
        | Options::ENABLE_WIKILINKS
}

fn heading_level(l: HeadingLevel) -> u8 {
    match l {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

fn kind_of(tag: &Tag) -> Kind {
    match tag {
        Tag::Heading { level, .. } => Kind::Heading(heading_level(*level)),
        Tag::Strong => Kind::Strong,
        Tag::Emphasis => Kind::Emphasis,
        Tag::Strikethrough => Kind::Strike,
        Tag::Link { .. } => Kind::Link,
        Tag::Image { .. } => Kind::Image,
        Tag::BlockQuote(_) => Kind::Quote,
        Tag::CodeBlock(CodeBlockKind::Fenced(_)) => Kind::FencedCode,
        Tag::Item => Kind::Item,
        Tag::Table(_) => Kind::Table,
        Tag::MetadataBlock(_) => Kind::Frontmatter,
        _ => Kind::Other,
    }
}

/// Analyze a whole markdown document.
pub fn analyze(text: &str) -> Vec<Span> {
    analyze_region(text, true)
}

/// Analyze a self-contained run of whole blocks. `doc_start` says whether
/// it begins at the top of the document (the only place frontmatter counts).
pub fn analyze_region(text: &str, doc_start: bool) -> Vec<Span> {
    let fm = if doc_start { frontmatter_len(text) } else { 0 };
    let mut out = analyze_blocks(&text[fm..]);
    if fm > 0 {
        for s in &mut out {
            s.range = s.range.start + fm..s.range.end + fm;
        }
        out.push(Span {
            range: trim_newline(text, 0..fm),
            style: Style::Frontmatter,
        });
        for (range, part) in crate::frontmatter::parts(&text[..fm]) {
            let style = match part {
                crate::frontmatter::Part::Fence => Style::FmFence,
                crate::frontmatter::Part::Key => Style::FmKey,
                crate::frontmatter::Part::Tag => Style::FmTag,
            };
            out.push(Span { range, style });
        }
    }
    out
}

/// Length of a YAML frontmatter block (`---` ... `---` or `...`) at the very
/// start of `text`, including its closing line; 0 if there is none.
pub fn frontmatter_len(text: &str) -> usize {
    let mut lines = text.split_inclusive('\n');
    if lines.next().map(str::trim_end) != Some("---") {
        return 0;
    }
    let mut pos = text.find('\n').map_or(text.len(), |i| i + 1);
    for line in lines {
        pos += line.len();
        if matches!(line.trim_end(), "---" | "...") {
            return pos;
        }
    }
    0
}

fn analyze_blocks(text: &str) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    let mut syntax: Vec<Range<usize>> = Vec::new();
    let mut stack: Vec<Open> = Vec::new();

    for (event, r) in Parser::new_ext(text, options()).into_offset_iter() {
        match event {
            Event::Start(tag) => {
                if let Some(p) = stack.last_mut() {
                    p.first.get_or_insert(r.start);
                }
                stack.push(Open {
                    kind: kind_of(&tag),
                    last: r.start,
                    range: r,
                    first: None,
                    task: None,
                });
            }
            Event::End(_) => {
                let Some(o) = stack.pop() else { continue };
                if let Some(p) = stack.last_mut() {
                    p.last = o.range.end;
                }
                finish(text, o, &mut out, &mut syntax);
            }
            leaf => {
                if let Some(p) = stack.last_mut() {
                    p.first.get_or_insert(r.start);
                    p.last = r.end;
                }
                // Mark the owning list item as a task. In loose lists the
                // marker sits inside a paragraph, not directly in the item.
                if matches!(leaf, Event::TaskListMarker(_))
                    && let Some(item) = stack.iter_mut().rev().find(|o| o.kind == Kind::Item)
                {
                    item.task = Some(r.start);
                }
                match leaf {
                    Event::Code(_) => {
                        let ticks = text[r.clone()].bytes().take_while(|&b| b == b'`').count();
                        out.push(Span {
                            range: r.clone(),
                            style: Style::Code,
                        });
                        syntax.push(r.start..r.start + ticks);
                        syntax.push(r.end - ticks..r.end);
                    }
                    Event::TaskListMarker(done) => out.push(Span {
                        range: r,
                        style: if done {
                            Style::TaskDone
                        } else {
                            Style::TaskOpen
                        },
                    }),
                    Event::Rule => {
                        let r = trim_newline(text, r);
                        out.push(Span {
                            range: r.clone(),
                            style: Style::Rule,
                        });
                        syntax.push(r);
                    }
                    _ => {}
                }
            }
        }
    }

    // Split syntax ranges at newlines so they never span lines.
    // Empty or inverted ranges (from odd parser output) are skipped, never sliced.
    for r in syntax.into_iter().filter(|r| r.start < r.end && r.end <= text.len()) {
        let mut start = r.start;
        for (i, b) in text[r.clone()].bytes().enumerate() {
            if b == b'\n' || b == b'\r' {
                let at = r.start + i;
                if at > start {
                    out.push(Span {
                        range: start..at,
                        style: Style::Syntax,
                    });
                }
                start = at + 1;
            }
        }
        if r.end > start {
            out.push(Span {
                range: start..r.end,
                style: Style::Syntax,
            });
        }
    }
    out
}

fn trim_newline(text: &str, mut r: Range<usize>) -> Range<usize> {
    while r.end > r.start && matches!(text.as_bytes()[r.end - 1], b'\n' | b'\r') {
        r.end -= 1;
    }
    r
}

/// Markers around an inline/heading element: [start, first child) and
/// [last child end, end). With no children, the whole element is syntax.
/// Children can be reported outside their parent (a task marker before the
/// setext heading it sits in), so the ranges are clamped to the element.
fn wrap_markers(o: &Open, syntax: &mut Vec<Range<usize>>) {
    let (start, end) = (o.range.start, o.range.end);
    match o.first {
        Some(first) => {
            syntax.push(start..first.clamp(start, end));
            syntax.push(o.last.clamp(start, end)..end);
        }
        None => syntax.push(o.range.clone()),
    }
}

fn finish(text: &str, o: Open, out: &mut Vec<Span>, syntax: &mut Vec<Range<usize>>) {
    let span = |style| Span {
        range: trim_newline(text, o.range.clone()),
        style,
    };
    match o.kind {
        Kind::Heading(n) => {
            out.push(span(Style::Heading(n)));
            wrap_markers(&o, syntax);
        }
        Kind::Strong | Kind::Emphasis | Kind::Strike | Kind::Link | Kind::Image => {
            out.push(span(match o.kind {
                Kind::Strong => Style::Strong,
                Kind::Emphasis => Style::Emphasis,
                Kind::Strike => Style::Strike,
                Kind::Link => Style::Link,
                _ => Style::Image,
            }));
            wrap_markers(&o, syntax);
        }
        Kind::Quote => {
            out.push(span(Style::Quote));
            // "> " (possibly nested "> > ") at the start of every line.
            let mut pos = o.range.start;
            for line in text[o.range.clone()].split_inclusive('\n') {
                let n = line
                    .bytes()
                    .take_while(|&b| b == b'>' || b == b' ' || b == b'\t')
                    .count();
                if line.as_bytes()[..n].contains(&b'>') {
                    syntax.push(pos..pos + n);
                }
                pos += line.len();
            }
        }
        Kind::FencedCode => {
            let r = trim_newline(text, o.range.clone());
            out.push(Span {
                range: r.clone(),
                style: Style::CodeBlock,
            });
            let body = &text[r.clone()];
            let first_end = body.find('\n').map_or(r.end, |i| r.start + i);
            syntax.push(r.start..first_end);
            if let Some(i) = body.rfind('\n') {
                let last = body[i + 1..].trim_start();
                if last.starts_with("```") || last.starts_with("~~~") {
                    syntax.push(r.start + i + 1..r.end);
                }
            }
        }
        Kind::Item => {
            if let Some(first) = o.first {
                let mark = o.range.start..o.task.map_or(first, |t| t.min(first));
                if o.task.is_some() {
                    syntax.push(mark);
                } else {
                    out.push(Span {
                        range: trim_newline(text, mark),
                        style: Style::ListMark,
                    });
                }
            }
        }
        Kind::Table => out.push(span(Style::Table)),
        Kind::Frontmatter => out.push(span(Style::Frontmatter)),
        Kind::Other => {}
    }
}

/// True for a line that opens or closes a fenced code block.
pub fn is_fence(line: &str) -> bool {
    let t = line.trim_start_matches(' ');
    line.len() - t.len() <= 3 && (t.starts_with("```") || t.starts_with("~~~"))
}

// ---------------------------------------------------------------- tables ----

/// Column alignment from a table's delimiter row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// Byte ranges of the cells of a table row (between unescaped pipes,
/// trimmed of spaces). Leading and trailing pipes are optional.
pub fn table_cells(line: &str) -> Vec<Range<usize>> {
    let bytes = line.as_bytes();
    let mut cuts = Vec::new();
    let mut code = false;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'`' => code = !code,
            b'|' if !code && (i == 0 || bytes[i - 1] != b'\\') => cuts.push(i),
            _ => {}
        }
    }
    let mut start = 0;
    let mut cells = Vec::new();
    for (n, &cut) in cuts.iter().enumerate() {
        if n == 0 && line[..cut].trim().is_empty() {
            start = cut + 1; // leading pipe
            continue;
        }
        cells.push(start..cut);
        start = cut + 1;
    }
    if !line[start..].trim().is_empty() {
        cells.push(start..line.len());
    }
    cells
        .into_iter()
        .map(|r| {
            let s = &line[r.clone()];
            let lead = s.len() - s.trim_start().len();
            r.start + lead..r.start + s.trim_end().len().max(lead)
        })
        .collect()
}

/// Alignment of each column, from the delimiter row (`:--`, `:-:`, `--:`).
pub fn table_aligns(delim: &str) -> Vec<Align> {
    table_cells(delim)
        .into_iter()
        .map(|r| {
            let c = &delim[r];
            match (c.starts_with(':'), c.ends_with(':') && c.len() > 1) {
                (true, true) => Align::Center,
                (false, true) => Align::Right,
                _ => Align::Left,
            }
        })
        .collect()
}

/// Whether `style` is an inline element whose markers show only while the
/// cursor is in it (Obsidian's live preview).
pub fn is_inline_element(style: Style) -> bool {
    matches!(
        style,
        Style::Strong | Style::Emphasis | Style::Strike | Style::Code | Style::Link | Style::Image
    )
}

/// The inline element each syntax span in `spans` belongs to: the smallest
/// inline element that contains it and starts or ends with it. Returns
/// (marker, element) range pairs; block markers (`#`, `>`, list markers,
/// fences) aren't in it, as they show on the cursor line.
pub fn inline_markers(spans: &[Span]) -> Vec<(Range<usize>, Range<usize>)> {
    let elements: Vec<&Range<usize>> = spans
        .iter()
        .filter(|s| is_inline_element(s.style))
        .map(|s| &s.range)
        .collect();
    spans
        .iter()
        .filter(|s| s.style == Style::Syntax)
        .filter_map(|s| {
            let m = &s.range;
            elements
                .iter()
                .filter(|e| e.start <= m.start && m.end <= e.end && (e.start == m.start || e.end == m.end))
                .min_by_key(|e| e.end - e.start)
                .map(|e| (m.clone(), (*e).clone()))
        })
        .collect()
}

/// [`inline_markers`] for one line of a note, parsed on its own (leading
/// indentation dropped, so it isn't read as a code block). Ranges are byte
/// offsets into `line`.
pub fn line_inline_markers(line: &str) -> Vec<(Range<usize>, Range<usize>)> {
    let body = line.trim_start_matches([' ', '\t']);
    let off = line.len() - body.len();
    let spans = analyze_region(body, false);
    inline_markers(&spans)
        .into_iter()
        .map(|(m, e)| (m.start + off..m.end + off, e.start + off..e.end + off))
        .collect()
}

/// Inline markdown rendered for display outside the editor's text (table
/// cells): the text with syntax markers removed, plus styled byte ranges
/// into that text. `\|` becomes `|`.
pub fn render_inline(text: &str) -> (String, Vec<Span>) {
    let spans = analyze_region(text, false);
    let mut removed: Vec<Range<usize>> = spans
        .iter()
        .filter(|s| s.style == Style::Syntax)
        .map(|s| s.range.clone())
        .collect();
    removed.extend(text.match_indices("\\|").map(|(i, _)| i..i + 1));
    removed.sort_by_key(|r| r.start);
    // Merge overlaps.
    let mut merged: Vec<Range<usize>> = Vec::new();
    for r in removed {
        match merged.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => merged.push(r),
        }
    }
    let map = |pos: usize| -> usize {
        let mut out = pos;
        for r in &merged {
            if r.start >= pos {
                break;
            }
            out -= r.end.min(pos) - r.start;
        }
        out
    };
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for r in &merged {
        out.push_str(&text[at..r.start]);
        at = r.end;
    }
    out.push_str(&text[at..]);
    let styled = spans
        .into_iter()
        .filter(|s| s.style != Style::Syntax)
        .map(|s| Span {
            range: map(s.range.start)..map(s.range.end),
            style: s.style,
        })
        .filter(|s| !s.range.is_empty())
        .collect();
    (out, styled)
}

#[cfg(test)]
mod tests {
    #[test]
    fn inline_markers_belong_to_their_element() {
        let l = "## **b [l](u)** `c` x";
        let mut pairs = super::line_inline_markers(l);
        pairs.sort_by_key(|(m, _)| m.start);
        let got: Vec<(&str, &str)> = pairs
            .into_iter()
            .map(|(m, e)| (&l[m], &l[e]))
            .collect();
        assert_eq!(
            got,
            [
                ("**", "**b [l](u)**"),
                ("[", "[l](u)"),
                ("](u)", "[l](u)"),
                ("**", "**b [l](u)**"),
                ("`", "`c`"),
                ("`", "`c`"),
            ]
        );
        // Indented continuation lines aren't code; headings' "#" isn't inline.
        assert_eq!(super::line_inline_markers("    *e*").len(), 2);
        assert!(super::line_inline_markers("# h").is_empty());
    }

    /// A task marker reported before the setext heading it sits in made an
    /// inverted syntax range, and slicing it panicked (an abort in the apps).
    #[test]
    fn task_marker_before_setext_heading_does_not_panic() {
        let t = "tags: [a, b]\n- [ ] tags: [a, b]\n  ---\n1. ---\n```rust\n> #";
        for s in analyze_region(t, false) {
            assert!(s.range.start <= s.range.end && s.range.end <= t.len(), "{s:?}");
        }
    }

    /// Random markdown from awkward pieces: analysis never panics and every
    /// span stays inside the text, on char boundaries.
    #[test]
    fn random_markdown_never_panics() {
        const PIECES: &[&str] = &[
            "\n", "\n\n", "text ", "**", "*", "`", "~~", "# ", "## ", "> ", "- ", "- [ ] ", "- [x] ", "1. ",
            "```\n", "```rust\n", "---\n", "| a | b |\n", "|---|---|\n", "[l](x.md) ", "![i](p.png)", "  ",
            "tags: [a, b]\n", "    indented\n", "😀", "\r\n", "<b>", "[[w]]",
        ];
        let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut rnd = |n: usize| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x % n as u64) as usize
        };
        for _ in 0..30_000 {
            let mut t = String::new();
            for _ in 0..1 + rnd(12) {
                t.push_str(PIECES[rnd(PIECES.len())]);
            }
            for spans in [analyze(&t), analyze_region(&t, false)] {
                for s in spans {
                    assert!(s.range.start <= s.range.end && s.range.end <= t.len(), "{t:?} {s:?}");
                    assert!(t.is_char_boundary(s.range.start) && t.is_char_boundary(s.range.end), "{t:?} {s:?}");
                }
            }
        }
    }

    use super::*;

    #[test]
    fn table_cell_ranges() {
        let row = "| Bloom | Arts Centre | 80 |";
        let cells: Vec<&str> = table_cells(row).into_iter().map(|r| &row[r]).collect();
        assert_eq!(cells, ["Bloom", "Arts Centre", "80"]);
        let row = "a | `x|y` | b \\| c";
        let cells: Vec<&str> = table_cells(row).into_iter().map(|r| &row[r]).collect();
        assert_eq!(cells, ["a", "`x|y`", "b \\| c"]);
        let row = "|  | x |";
        let cells: Vec<&str> = table_cells(row).into_iter().map(|r| &row[r]).collect();
        assert_eq!(cells, ["", "x"]);
        assert_eq!(
            table_aligns("| --- | :-: | --: | :-- |"),
            [Align::Left, Align::Center, Align::Right, Align::Left]
        );
    }

    #[test]
    fn inline_rendering() {
        let (text, spans) = render_inline("a **bold** and [link](http://x) `c`");
        assert_eq!(text, "a bold and link c");
        let get = |st: Style| {
            spans
                .iter()
                .filter(|s| s.style == st)
                .map(|s| &text[s.range.clone()])
                .collect::<Vec<_>>()
        };
        assert_eq!(get(Style::Strong), ["bold"]);
        assert_eq!(get(Style::Link), ["link"]);
        assert_eq!(get(Style::Code), ["c"]);
        assert_eq!(render_inline("x \\| y").0, "x | y");
    }

    fn find(spans: &[Span], text: &str, style: Style) -> Vec<String> {
        spans
            .iter()
            .filter(|s| s.style == style)
            .map(|s| text[s.range.clone()].to_string())
            .collect()
    }

    #[test]
    fn heading() {
        let t = "# Title\n";
        let s = analyze(t);
        assert_eq!(find(&s, t, Style::Heading(1)), ["# Title"]);
        assert_eq!(find(&s, t, Style::Syntax), ["# "]);
    }

    #[test]
    fn emphasis_and_code() {
        let t = "a **bold** and *it* and `code` and ~~gone~~\n";
        let s = analyze(t);
        assert_eq!(find(&s, t, Style::Strong), ["**bold**"]);
        assert_eq!(find(&s, t, Style::Emphasis), ["*it*"]);
        assert_eq!(find(&s, t, Style::Code), ["`code`"]);
        assert_eq!(find(&s, t, Style::Strike), ["~~gone~~"]);
        let mut syn = find(&s, t, Style::Syntax);
        syn.sort();
        assert_eq!(syn, ["*", "*", "**", "**", "`", "`", "~~", "~~"]);
    }

    #[test]
    fn link_hides_url() {
        let t = "see [docs](https://x.org) now\n";
        let s = analyze(t);
        assert_eq!(find(&s, t, Style::Link), ["[docs](https://x.org)"]);
        assert_eq!(find(&s, t, Style::Syntax), ["[", "](https://x.org)"]);
    }

    #[test]
    fn wikilinks_show_name_or_alias() {
        let t = "a [[Plan]] b [[work/Plan|the plan]] c\n";
        let s = analyze(t);
        assert_eq!(find(&s, t, Style::Link), ["[[Plan]]", "[[work/Plan|the plan]]"]);
        assert_eq!(find(&s, t, Style::Syntax), ["[[", "]]", "[[work/Plan|", "]]"]);
    }

    #[test]
    fn nested_inline() {
        let t = "**bold *both***\n";
        let s = analyze(t);
        assert_eq!(find(&s, t, Style::Strong), ["**bold *both***"]);
        assert_eq!(find(&s, t, Style::Emphasis), ["*both*"]);
    }

    #[test]
    fn tasks_and_lists() {
        let t = "- [ ] todo\n- [x] done\n- plain\n1. one\n";
        let s = analyze(t);
        assert_eq!(find(&s, t, Style::TaskOpen), ["[ ]"]);
        assert_eq!(find(&s, t, Style::TaskDone), ["[x]"]);
        assert_eq!(find(&s, t, Style::Syntax), ["- ", "- "]);
        assert_eq!(find(&s, t, Style::ListMark), ["- ", "1. "]);
    }

    #[test]
    fn loose_task_list() {
        let t = "- [ ] one\n\n- [x] two\n";
        let s = analyze(t);
        assert_eq!(find(&s, t, Style::Syntax), ["- ", "- "]);
        assert!(find(&s, t, Style::ListMark).is_empty());
        assert_eq!(find(&s, t, Style::TaskOpen), ["[ ]"]);
    }

    #[test]
    fn quote_markers_per_line() {
        let t = "> one\n> two\n";
        let s = analyze(t);
        assert_eq!(find(&s, t, Style::Syntax), ["> ", "> "]);
    }

    #[test]
    fn fenced_code() {
        let t = "```rust\nlet a = **b**;\n```\nafter\n";
        let s = analyze(t);
        assert_eq!(
            find(&s, t, Style::CodeBlock),
            ["```rust\nlet a = **b**;\n```"]
        );
        assert_eq!(find(&s, t, Style::Syntax), ["```rust", "```"]);
        assert!(find(&s, t, Style::Strong).is_empty());
    }

    #[test]
    fn setext_heading_marker_excludes_newline() {
        let t = "Title\n=====\n";
        let s = analyze(t);
        assert_eq!(find(&s, t, Style::Syntax), ["====="]);
        assert!(
            s.iter()
                .all(|x| x.style != Style::Syntax || !t[x.range.clone()].contains('\n'))
        );
    }

    #[test]
    fn rule_and_frontmatter() {
        let t = "---\ntitle: x\n---\n\ntext\n\n***\n";
        let s = analyze(t);
        assert_eq!(find(&s, t, Style::Frontmatter), ["---\ntitle: x\n---"]);
        assert_eq!(find(&s, t, Style::Rule), ["***"]);
        assert_eq!(find(&s, t, Style::FmKey), ["title:"]);
        assert_eq!(find(&s, t, Style::FmFence), ["---", "---"]);
    }

    #[test]
    fn frontmatter_only_at_document_start() {
        let t = "intro\n\n---\nnot: yaml\n---\n";
        assert!(find(&analyze(t), t, Style::Frontmatter).is_empty());
        let t = "---\na: 1\n---\n# H\n";
        assert!(find(&analyze_region(t, false), t, Style::Frontmatter).is_empty());
        assert_eq!(find(&analyze(t), t, Style::Frontmatter), ["---\na: 1\n---"]);
        assert_eq!(find(&analyze(t), t, Style::Heading(1)), ["# H"]);
        // Unclosed: not frontmatter.
        let t = "---\na: 1\n";
        assert!(find(&analyze(t), t, Style::Frontmatter).is_empty());
    }

    #[test]
    fn unicode_offsets_are_char_boundaries() {
        let t = "# Héllo 🌍 **wörld**\n";
        for s in analyze(t) {
            assert!(t.is_char_boundary(s.range.start) && t.is_char_boundary(s.range.end));
        }
    }

    #[test]
    fn fence_detection() {
        assert!(is_fence("```rust"));
        assert!(is_fence("   ~~~"));
        assert!(!is_fence("    ```"));
        assert!(!is_fence("text ```"));
    }
}
