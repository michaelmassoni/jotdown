//! Quick capture: shared text, links and images appended to an inbox note.

/// The inbox note's name at the top of the vault.
pub const INBOX: &str = "Inbox.md";

/// One inbox entry for shared `text` (and the share's `subject`, e.g. a
/// page title): a lone URL with a subject becomes `- [subject](url)`, other
/// text a list item (later lines indented under it).
pub fn entry(text: &str, subject: Option<&str>) -> String {
    let text = text.trim();
    let subject = subject.map(str::trim).filter(|s| !s.is_empty());
    let is_url = !text.contains(char::is_whitespace) && text.contains("://");
    if is_url {
        return match subject {
            Some(s) if s != text => format!("- [{}]({text})", s.replace(['[', ']'], "")),
            _ => format!("- <{text}>"),
        };
    }
    // A subject plus text (shared from a mail or a note app): subject first.
    let body = match subject {
        Some(s) if !text.starts_with(s) => format!("{s}: {text}"),
        _ => text.to_string(),
    };
    let mut lines = body.lines().filter(|l| !l.trim().is_empty());
    let first = lines.next().unwrap_or("");
    let mut out = format!("- {first}");
    for l in lines {
        out.push_str("\n  ");
        out.push_str(l.trim_end());
    }
    out
}

/// `existing` note text with `entry` added at the end on its own line (a new
/// inbox starts with a heading).
pub fn append(existing: Option<&str>, entry: &str) -> String {
    let mut out = existing.unwrap_or("# Inbox\n\n").to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(entry);
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries() {
        assert_eq!(entry("https://x.org/a", Some("A [page]")), "- [A page](https://x.org/a)");
        assert_eq!(entry("https://x.org/a", None), "- <https://x.org/a>");
        assert_eq!(entry("buy milk", None), "- buy milk");
        assert_eq!(entry("line one\n\nline two", None), "- line one\n  line two");
        assert_eq!(entry("details here", Some("Meeting")), "- Meeting: details here");
    }

    #[test]
    fn appends_on_new_lines() {
        assert_eq!(append(None, "- a"), "# Inbox\n\n- a\n");
        assert_eq!(append(Some("# Inbox\n\n- a"), "- b"), "# Inbox\n\n- a\n- b\n");
    }
}
