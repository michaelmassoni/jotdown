//! Tasks (`- [ ] …`) across notes: finding them, and ticking one in its file.

use crate::markdown::{frontmatter_len, is_fence};

/// A task line in a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    /// 0-based line number.
    pub line: usize,
    pub done: bool,
    /// The task's text after `[ ] `, as written.
    pub text: String,
    /// Leading spaces (nesting).
    pub indent: usize,
}

/// `- [ ] text` / `* [x] text` / `1. [ ] text`: (indent, done, text).
fn parse(line: &str) -> Option<(usize, bool, &str)> {
    let body = line.trim_start_matches([' ', '\t']);
    let indent = line.len() - body.len();
    let after = if let Some(r) = body.strip_prefix("- ").or_else(|| body.strip_prefix("* ")).or_else(|| body.strip_prefix("+ ")) {
        r
    } else {
        let digits = body.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 || digits > 9 {
            return None;
        }
        body[digits..].strip_prefix(". ").or_else(|| body[digits..].strip_prefix(") "))?
    };
    let (done, text) = match after.strip_prefix("[ ] ") {
        Some(t) => (false, t),
        None => (true, after.strip_prefix("[x] ").or_else(|| after.strip_prefix("[X] "))?),
    };
    Some((indent, done, text))
}

/// The tasks in a note, skipping frontmatter and fenced code blocks.
pub fn scan(text: &str) -> Vec<Task> {
    let fm = frontmatter_len(text);
    let fm_lines = text[..fm].matches('\n').count();
    let mut in_fence = false;
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate().skip(fm_lines) {
        if is_fence(line) {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if let Some((indent, done, t)) = parse(line) {
            out.push(Task { line: i, done, text: t.trim_end().to_string(), indent });
        }
    }
    out
}

/// `text` with the task on `line` ticked or unticked, if that line is still a
/// task reading `expect` (the note may have changed since it was listed).
pub fn toggle(text: &str, line: usize, expect: &str) -> Option<String> {
    let mut start = 0;
    for (i, l) in text.split_inclusive('\n').enumerate() {
        if i == line {
            let content = l.trim_end_matches(['\n', '\r']);
            let (indent, done, t) = parse(content)?;
            if t.trim_end() != expect {
                return None;
            }
            // The `[` sits after the indent and the marker; flip the character inside.
            let mark = indent + content[indent..].find('[')? + 1;
            let mut out = String::with_capacity(text.len());
            out.push_str(&text[..start + mark]);
            out.push(if done { ' ' } else { 'x' });
            out.push_str(&text[start + mark + 1..]);
            return Some(out);
        }
        start += l.len();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_tasks_outside_code_and_frontmatter() {
        let t = "---\ntags: [x]\n---\n- [ ] one\n  - [x] two\n```\n- [ ] not a task\n```\n1. [ ] three\n- plain\n";
        let tasks = scan(t);
        assert_eq!(
            tasks.iter().map(|t| (t.line, t.done, t.text.as_str(), t.indent)).collect::<Vec<_>>(),
            [(3, false, "one", 0), (4, true, "two", 2), (8, false, "three", 0)]
        );
    }

    #[test]
    fn toggles_only_the_expected_task() {
        let t = "a\n- [ ] buy milk\r\n  * [X] done\n";
        assert_eq!(toggle(t, 1, "buy milk").unwrap(), "a\n- [x] buy milk\r\n  * [X] done\n");
        assert_eq!(toggle(t, 2, "done").unwrap(), "a\n- [ ] buy milk\r\n  * [ ] done\n");
        // Changed since listed, or not a task: nothing.
        assert_eq!(toggle(t, 1, "buy eggs"), None);
        assert_eq!(toggle(t, 0, "a"), None);
    }
}
