//! Formatting commands as pure text edits: given the note and the selection
//! (byte offsets), return one replacement and the new selection. The
//! Android format bar uses these; the semantics follow the Linux editor's
//! selection format bar (`linux/src/editor.rs`, `apply_format`).

use std::ops::Range;

/// Replace `range` with `insert`, then select `sel` (offsets in the new text).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub range: Range<usize>,
    pub insert: String,
    pub sel: Range<usize>,
}

/// List kinds the bar toggles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKind {
    Bullet,
    Task,
    Numbered,
}

/// Wraps the selection in `marker` (`**`, `*`, `~~`, `` ` ``), or unwraps it
/// when the markers are already there (around or just inside the
/// selection). With no selection, inserts a pair with the cursor between.
pub fn wrap(text: &str, sel: Range<usize>, marker: &str) -> Change {
    let n = marker.len();
    let mc = marker.as_bytes()[0];
    // A lone `*` next to `**` is bold, not italic.
    let fits = |run: usize| run >= n && !(n == 1 && mc == b'*' && run == 2);
    let (s, e) = (sel.start, sel.end);
    if s == e {
        return Change { range: s..s, insert: format!("{marker}{marker}"), sel: s + n..s + n };
    }
    let b = text.as_bytes();
    let before = b[..s].iter().rev().take_while(|&&c| c == mc).count();
    let after = b[e..].iter().take_while(|&&c| c == mc).count();
    let inner = &text[s..e];
    let inner_run = inner.bytes().take_while(|&c| c == mc).count();
    let inner_end = inner.bytes().rev().take_while(|&c| c == mc).count();
    if fits(before) && fits(after) {
        Change { range: s - n..e + n, insert: inner.to_string(), sel: s - n..e - n }
    } else if inner.len() >= 2 * n && fits(inner_run) && fits(inner_end) {
        Change { range: s..e, insert: inner[n..inner.len() - n].to_string(), sel: s..e - 2 * n }
    } else {
        Change { range: s..e, insert: format!("{marker}{inner}{marker}"), sel: s + n..e + n }
    }
}

/// `[selection](url)` with "url" selected; a selected URL becomes `[](url)`
/// with the cursor in the brackets; no selection gives `[](url)`.
pub fn link(text: &str, sel: Range<usize>) -> Change {
    let (s, e) = (sel.start, sel.end);
    let inner = &text[s..e];
    if s == e {
        Change { range: s..s, insert: "[](url)".into(), sel: s + 1..s + 1 }
    } else if inner.contains("://") {
        Change { range: s..e, insert: format!("[]({inner})"), sel: s + 1..s + 1 }
    } else {
        let u = s + inner.len() + 3;
        Change { range: s..e, insert: format!("[{inner}](url)"), sel: u..u + 3 }
    }
}

/// Whole lines covered by the selection: from the first line's start to the
/// last line's end (a selection ending at a line start doesn't take that line).
fn lines_of(text: &str, sel: &Range<usize>) -> Range<usize> {
    let start = text[..sel.start].rfind('\n').map_or(0, |i| i + 1);
    let mut end_at = sel.end;
    if sel.end > sel.start && text[..sel.end].ends_with('\n') {
        end_at -= 1;
    }
    let end = text[end_at..].find('\n').map_or(text.len(), |i| end_at + i);
    start..end.max(start)
}

/// Rewrites every line in the selection with `f`, keeping the selection on
/// the lines (or the cursor at the end of the last one).
fn map_lines(text: &str, sel: Range<usize>, mut f: impl FnMut(usize, &str) -> String) -> Change {
    let r = lines_of(text, &sel);
    let mut out = String::new();
    for (i, line) in text[r.clone()].split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(&f(i, line));
    }
    let new_end = r.start + out.len();
    let sel = if sel.start == sel.end { new_end..new_end } else { r.start..new_end };
    Change { range: r, insert: out, sel }
}

fn split_indent(line: &str) -> (&str, &str) {
    let body = line.trim_start_matches([' ', '\t']);
    (&line[..line.len() - body.len()], body)
}

/// `#`s and the space after them, if `body` is a heading.
fn heading_prefix(body: &str) -> usize {
    let hashes = body.bytes().take_while(|&c| c == b'#').count();
    if (1..=6).contains(&hashes) && body[hashes..].starts_with(' ') { hashes + 1 } else { 0 }
}

/// H1 → H2 → H3 → paragraph → H1 for every non-blank selected line, by the
/// first line's level.
pub fn cycle_heading(text: &str, sel: Range<usize>) -> Change {
    let r = lines_of(text, &sel);
    let first = text[r.clone()].split('\n').next().unwrap_or("");
    let level = heading_prefix(split_indent(first).1).saturating_sub(1);
    let next = match level {
        0 => "# ",
        1 => "## ",
        2 => "### ",
        _ => "",
    };
    map_lines(text, sel, |_, line| {
        if line.trim().is_empty() {
            return line.to_string();
        }
        let (indent, body) = split_indent(line);
        format!("{indent}{next}{}", &body[heading_prefix(body)..])
    })
}

/// Adds `> ` to every selected line, or removes it if all have it.
pub fn toggle_quote(text: &str, sel: Range<usize>) -> Change {
    let r = lines_of(text, &sel);
    let all = text[r].split('\n').all(|l| split_indent(l).1.starts_with('>'));
    map_lines(text, sel, |_, line| {
        let (indent, body) = split_indent(line);
        if all {
            let rest = body.strip_prefix("> ").or_else(|| body.strip_prefix('>')).unwrap_or(body);
            format!("{indent}{rest}")
        } else if body.starts_with('>') {
            line.to_string()
        } else {
            format!("{indent}> {body}")
        }
    })
}

/// The list marker at the start of `body` (`- `, `- [ ] `, `1. `), if any, and its kind.
fn list_prefix(body: &str) -> (usize, Option<ListKind>) {
    let b = body.as_bytes();
    if b.len() >= 2 && matches!(b[0], b'-' | b'*' | b'+') && b[1] == b' ' {
        let rest = &body[2..];
        if rest.len() >= 4 && rest.starts_with('[') && matches!(rest.as_bytes()[1], b' ' | b'x' | b'X') && rest[2..].starts_with("] ") {
            return (6, Some(ListKind::Task));
        }
        return (2, Some(ListKind::Bullet));
    }
    let digits = body.bytes().take_while(u8::is_ascii_digit).count();
    if (1..=9).contains(&digits) && matches!(b.get(digits), Some(b'.' | b')')) && b.get(digits + 1) == Some(&b' ') {
        return (digits + 2, Some(ListKind::Numbered));
    }
    (0, None)
}

/// Makes every non-blank selected line a `kind` list item (replacing another
/// kind of marker), or plain text again if they all already are.
pub fn toggle_list(text: &str, sel: Range<usize>, kind: ListKind) -> Change {
    let r = lines_of(text, &sel);
    let all = text[r]
        .split('\n')
        .filter(|l| !l.trim().is_empty())
        .all(|l| list_prefix(split_indent(l).1).1 == Some(kind));
    let mut n = 0;
    map_lines(text, sel, |_, line| {
        if line.trim().is_empty() {
            return line.to_string();
        }
        let (indent, body) = split_indent(line);
        let (len, _) = list_prefix(body);
        let rest = &body[len..];
        if all {
            return format!("{indent}{rest}");
        }
        n += 1;
        let marker = match kind {
            ListKind::Bullet => "- ".to_string(),
            ListKind::Task => "- [ ] ".to_string(),
            ListKind::Numbered => format!("{n}. "),
        };
        format!("{indent}{marker}{rest}")
    })
}

/// Indents every selected line (two spaces, or a tab if the note's indented
/// lines use tabs), or outdents by one level.
pub fn indent(text: &str, sel: Range<usize>, out: bool) -> Change {
    let unit = if text.lines().any(|l| l.starts_with('\t')) { "\t" } else { "  " };
    let change = map_lines(text, sel.clone(), |_, line| {
        if out {
            line.strip_prefix(unit)
                .or_else(|| line.strip_prefix('\t'))
                .or_else(|| line.strip_prefix(' '))
                .unwrap_or(line)
                .to_string()
        } else if line.is_empty() {
            line.to_string()
        } else {
            format!("{unit}{line}")
        }
    });
    // Keep a lone cursor where it was in its line, rather than at the end.
    if sel.start == sel.end {
        let line_start = change.range.start;
        let col = sel.start - line_start;
        let old_line = &text[line_start..];
        let old_indent = old_line.len() - old_line.trim_start_matches([' ', '\t']).len();
        let new_line = &change.insert;
        let new_indent = new_line.len() - new_line.trim_start_matches([' ', '\t']).len();
        let at = (line_start + col + new_indent).saturating_sub(old_indent).max(line_start);
        let at = at.min(line_start + new_line.split('\n').next().map_or(0, str::len));
        return Change { sel: at..at, ..change };
    }
    change
}

/// The list marker in the part of a line before the cursor: indent, marker
/// (`- `, `* [x] `, `12. `), rest (as Linux `list_prefix`).
fn list_parts(line: &str) -> Option<(&str, &str, &str)> {
    let (indent, body) = split_indent(line);
    let bullet = if body.starts_with("- ") || body.starts_with("* ") || body.starts_with("+ ") {
        2
    } else {
        let digits = body.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 || digits > 9 {
            return None;
        }
        let after = &body[digits..];
        if after.starts_with(". ") || after.starts_with(") ") { digits + 2 } else { return None }
    };
    let task = ["[ ] ", "[x] ", "[X] "].iter().find(|t| body[bullet..].starts_with(*t)).map_or(0, |t| t.len());
    let (marker, rest) = body.split_at(bullet + task);
    Some((indent, marker, rest))
}

/// "- [x] " → "- [ ] ", "3. " → "4. ", "- " → "- ".
fn next_marker(marker: &str) -> String {
    let digits = marker.bytes().take_while(u8::is_ascii_digit).count();
    let mut out = if digits > 0 {
        let n: u64 = marker[..digits].parse().unwrap_or(0);
        format!("{}{}", n + 1, &marker[digits..digits + 2])
    } else {
        marker[..2].to_string()
    };
    if marker.contains('[') {
        out.push_str("[ ] ");
    }
    out
}

/// Enter pressed at `cursor` on a list item: continue the list with the
/// next marker, or end it (remove the marker) on an empty item at the line's
/// end. `None` when it's not a list line: a plain newline. Same as the Linux
/// editor's `continue_list`.
pub fn enter(text: &str, cursor: usize) -> Option<Change> {
    let line_start = text[..cursor].rfind('\n').map_or(0, |i| i + 1);
    let (indent, marker, rest) = list_parts(&text[line_start..cursor])?;
    let at_end = text[cursor..].starts_with('\n') || cursor == text.len();
    if rest.trim().is_empty() && at_end {
        return Some(Change { range: line_start..cursor, insert: String::new(), sel: line_start..line_start });
    }
    let insert = format!("\n{indent}{}", next_marker(marker));
    let end = cursor + insert.len();
    Some(Change { range: cursor..cursor, insert, sel: end..end })
}

/// Applies `c` to `text` (for tests and for callers that keep a String).
pub fn apply(text: &str, c: &Change) -> String {
    format!("{}{}{}", &text[..c.range.start], c.insert, &text[c.range.end..])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, sel: Range<usize>, f: impl Fn(&str, Range<usize>) -> Change) -> (String, String) {
        let c = f(text, sel);
        let out = apply(text, &c);
        let selected = out[c.sel.clone()].to_string();
        (out, selected)
    }

    #[test]
    fn wrap_and_unwrap() {
        assert_eq!(run("a word b", 2..6, |t, s| wrap(t, s, "**")), ("a **word** b".into(), "word".into()));
        assert_eq!(run("a **word** b", 4..8, |t, s| wrap(t, s, "**")), ("a word b".into(), "word".into()));
        assert_eq!(run("a **word** b", 2..10, |t, s| wrap(t, s, "**")), ("a word b".into(), "word".into()));
        // Italic inside bold adds a star rather than unwrapping the bold.
        assert_eq!(run("**word**", 2..6, |t, s| wrap(t, s, "*")).0, "***word***");
        let c = wrap("ab", 1..1, "`");
        assert_eq!((apply("ab", &c), c.sel), ("a``b".to_string(), 2..2));
    }

    #[test]
    fn links() {
        assert_eq!(run("see docs", 4..8, link), ("see [docs](url)".into(), "url".into()));
        let c = link("go https://x.org", 3..16);
        assert_eq!((apply("go https://x.org", &c), c.sel), ("go [](https://x.org)".to_string(), 4..4));
    }

    #[test]
    fn headings_cycle() {
        let t = "para\nnext";
        let (h1, _) = run(t, 1..1, cycle_heading);
        assert_eq!(h1, "# para\nnext");
        let (h2, _) = run(&h1, 1..1, cycle_heading);
        assert_eq!(h2, "## para\nnext");
        let (h3, _) = run(&h2, 1..1, cycle_heading);
        let (p, _) = run(&h3, 1..1, cycle_heading);
        assert_eq!(p, "para\nnext");
        // Both lines of a selection, by the first line's level.
        assert_eq!(run("a\nb", 0..3, cycle_heading).0, "# a\n# b");
    }

    #[test]
    fn quotes_toggle() {
        assert_eq!(run("a\nb", 0..3, toggle_quote).0, "> a\n> b");
        assert_eq!(run("> a\n> b", 0..7, toggle_quote).0, "a\nb");
    }

    #[test]
    fn lists_toggle_and_convert() {
        assert_eq!(run("a\n\nb", 0..4, |t, s| toggle_list(t, s, ListKind::Bullet)).0, "- a\n\n- b");
        assert_eq!(run("- a\n- b", 0..7, |t, s| toggle_list(t, s, ListKind::Bullet)).0, "a\nb");
        assert_eq!(run("- a\n  - b", 0..9, |t, s| toggle_list(t, s, ListKind::Task)).0, "- [ ] a\n  - [ ] b");
        assert_eq!(run("- [x] a\nb", 0..9, |t, s| toggle_list(t, s, ListKind::Numbered)).0, "1. a\n2. b");
        // Cursor only: the cursor's line, cursor left at its end.
        let c = toggle_list("x\ny", 2..2, ListKind::Task);
        assert_eq!((apply("x\ny", &c), c.sel), ("x\n- [ ] y".to_string(), 9..9));
    }

    #[test]
    fn indent_and_outdent() {
        let c = indent("- a\nb", 2..2, false);
        assert_eq!((apply("- a\nb", &c), c.sel), ("  - a\nb".to_string(), 4..4));
        assert_eq!(run("  - a\n  - b", 0..11, |t, s| indent(t, s, true)).0, "- a\n- b");
        assert_eq!(run("\tx", 0..2, |t, s| indent(t, s, false)).0, "\t\tx");
    }

    #[test]
    fn enter_continues_and_ends_lists() {
        let t = "- a";
        assert_eq!(apply(t, &enter(t, 3).unwrap()), "- a\n- ");
        let t = "  3. x";
        assert_eq!(apply(t, &enter(t, 6).unwrap()), "  3. x\n  4. ");
        let t = "- [x] done";
        assert_eq!(apply(t, &enter(t, 10).unwrap()), "- [x] done\n- [ ] ");
        // An empty item ends the list.
        let t = "- a\n- ";
        let c = enter(t, 6).unwrap();
        assert_eq!((apply(t, &c), c.sel), ("- a\n".to_string(), 4..4));
        // Mid-item Enter splits it with a new marker; not a list: plain newline.
        assert_eq!(apply("- ab", &enter("- ab", 3).unwrap()), "- a\n- b");
        assert_eq!(enter("plain", 5), None);
        assert_eq!(enter("2024 was", 8), None);
    }

    #[test]
    fn selection_ending_at_line_start_skips_that_line() {
        assert_eq!(run("a\nb\nc", 0..2, toggle_quote).0, "> a\nb\nc");
    }

    #[test]
    fn multibyte_text_is_safe() {
        assert_eq!(run("😀 é", 0..4, |t, s| wrap(t, s, "*")).0, "*😀* é");
        assert_eq!(run("😀\né", 5..5, cycle_heading).0, "😀\n# é");
    }
}
