//! Editing markdown tables as rows and columns, and writing them back
//! neatly aligned. Used by the table editing UI.
//!
//! Rows here exclude the delimiter line: row 0 is the header, rows 1.. are
//! the body. Cell text is kept as markdown source (`\|` stays escaped).

use crate::markdown::{table_aligns, table_cells, Align};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub rows: Vec<Vec<String>>,
    pub aligns: Vec<Align>,
}

impl Table {
    /// Parse a table's source lines (header, delimiter, body...). Rows are
    /// padded to the widest row so every row has every column.
    pub fn parse<S: AsRef<str>>(lines: &[S]) -> Option<Table> {
        if lines.len() < 2 {
            return None;
        }
        let mut aligns = table_aligns(lines[1].as_ref());
        let mut rows: Vec<Vec<String>> = lines
            .iter()
            .enumerate()
            .filter(|&(i, _)| i != 1)
            .map(|(_, l)| {
                let l = l.as_ref();
                table_cells(l).into_iter().map(|r| l[r].to_string()).collect()
            })
            .collect();
        let cols = rows.iter().map(Vec::len).max().unwrap_or(0).max(aligns.len()).max(1);
        for r in &mut rows {
            r.resize(cols, String::new());
        }
        aligns.resize(cols, Align::Left);
        Some(Table { rows, aligns })
    }

    pub fn cols(&self) -> usize {
        self.aligns.len()
    }

    /// The table as markdown lines, each column padded to its widest cell.
    pub fn to_markdown(&self) -> String {
        let width = display_width;
        let widths: Vec<usize> = (0..self.cols())
            .map(|c| self.rows.iter().map(|r| width(&r[c])).max().unwrap_or(0).max(3))
            .collect();
        let pad = |s: &str, w: usize, a: Align| {
            let gap = w - width(s);
            match a {
                Align::Right => format!("{}{s}", " ".repeat(gap)),
                Align::Center => {
                    format!("{}{s}{}", " ".repeat(gap / 2), " ".repeat(gap - gap / 2))
                }
                Align::Left => format!("{s}{}", " ".repeat(gap)),
            }
        };
        let line = |cells: Vec<String>| format!("| {} |", cells.join(" | "));
        let mut out = Vec::with_capacity(self.rows.len() + 1);
        for (i, row) in self.rows.iter().enumerate() {
            out.push(line(
                row.iter()
                    .zip(&widths)
                    .zip(&self.aligns)
                    .map(|((s, &w), &a)| pad(s, w, a))
                    .collect(),
            ));
            if i == 0 {
                out.push(line(
                    widths
                        .iter()
                        .zip(&self.aligns)
                        .map(|(&w, a)| match a {
                            Align::Left => "-".repeat(w),
                            Align::Center => format!(":{}:", "-".repeat(w - 2)),
                            Align::Right => format!("{}:", "-".repeat(w - 1)),
                        })
                        .collect(),
                ));
            }
        }
        out.join("\n")
    }

    /// Insert an empty body row so it becomes row `at` (1..=len).
    pub fn insert_row(&mut self, at: usize) {
        let at = at.clamp(1, self.rows.len());
        self.rows.insert(at, vec![String::new(); self.cols()]);
    }

    /// Delete body row `i` (the header can't be deleted).
    pub fn delete_row(&mut self, i: usize) -> bool {
        if i == 0 || i >= self.rows.len() {
            return false;
        }
        self.rows.remove(i);
        true
    }

    /// Move body row `from` to position `to` (both 1..len).
    pub fn move_row(&mut self, from: usize, to: usize) -> bool {
        let n = self.rows.len();
        if from == 0 || to == 0 || from >= n || to >= n || from == to {
            return false;
        }
        let r = self.rows.remove(from);
        self.rows.insert(to, r);
        true
    }

    /// Insert an empty column so it becomes column `at` (0..=cols).
    pub fn insert_col(&mut self, at: usize) {
        let at = at.min(self.cols());
        for r in &mut self.rows {
            r.insert(at, String::new());
        }
        self.aligns.insert(at, Align::Left);
    }

    /// Delete column `i`, unless it's the only one.
    pub fn delete_col(&mut self, i: usize) -> bool {
        if self.cols() <= 1 || i >= self.cols() {
            return false;
        }
        for r in &mut self.rows {
            r.remove(i);
        }
        self.aligns.remove(i);
        true
    }

    /// Move column `from` to position `to`.
    pub fn move_col(&mut self, from: usize, to: usize) -> bool {
        let n = self.cols();
        if from >= n || to >= n || from == to {
            return false;
        }
        for r in &mut self.rows {
            let c = r.remove(from);
            r.insert(to, c);
        }
        let a = self.aligns.remove(from);
        self.aligns.insert(to, a);
        true
    }

    /// Set a cell from plain text: pipes are escaped, line breaks become
    /// spaces, surrounding space is trimmed.
    pub fn set_cell(&mut self, row: usize, col: usize, text: &str) {
        let Some(cell) = self.rows.get_mut(row).and_then(|r| r.get_mut(col)) else {
            return;
        };
        let mut out = String::with_capacity(text.len());
        let mut prev = '\0';
        for c in text.trim().chars() {
            match c {
                '\n' | '\r' => out.push(' '),
                '|' if prev != '\\' => out.push_str("\\|"),
                c => out.push(c),
            }
            prev = c;
        }
        *cell = out;
    }
}


/// Columns `s` takes in a monospace terminal or editor: East Asian wide
/// characters and emoji count as two, combining marks and joiners as none.
/// A compact table covering the common ranges (no extra crate needed).
pub fn display_width(s: &str) -> usize {
    s.chars().map(char_width).sum()
}

fn char_width(c: char) -> usize {
    let u = c as u32;
    if u < 0x300 {
        return 1;
    }
    const ZERO: &[(u32, u32)] = &[
        (0x0300, 0x036F), // combining diacritics
        (0x200B, 0x200F), // zero-width space, joiners, marks
        (0x20D0, 0x20FF), // combining marks for symbols
        (0xFE00, 0xFE0F), // variation selectors
        (0xFE20, 0xFE2F),
        (0x1F3FB, 0x1F3FF), // skin-tone modifiers
        (0xE0000, 0xE01EF), // tags, variation selectors supplement
    ];
    const WIDE: &[(u32, u32)] = &[
        (0x1100, 0x115F), // Hangul Jamo
        (0x231A, 0x231B),
        (0x23E9, 0x23EC),
        (0x23F0, 0x23F0),
        (0x23F3, 0x23F3),
        (0x25FD, 0x25FE),
        (0x2614, 0x2615),
        (0x2648, 0x2653),
        (0x267F, 0x267F),
        (0x2693, 0x2693),
        (0x26A1, 0x26A1),
        (0x26AA, 0x26AB),
        (0x26BD, 0x26BE),
        (0x26C4, 0x26C5),
        (0x26CE, 0x26CE),
        (0x26D4, 0x26D4),
        (0x26EA, 0x26EA),
        (0x26F2, 0x26F3),
        (0x26F5, 0x26F5),
        (0x26FA, 0x26FA),
        (0x26FD, 0x26FD),
        (0x2705, 0x2705),
        (0x270A, 0x270B),
        (0x2728, 0x2728),
        (0x274C, 0x274C),
        (0x274E, 0x274E),
        (0x2753, 0x2755),
        (0x2757, 0x2757),
        (0x2795, 0x2797),
        (0x27B0, 0x27B0),
        (0x27BF, 0x27BF),
        (0x2B1B, 0x2B1C),
        (0x2B50, 0x2B50),
        (0x2B55, 0x2B55),
        (0x2E80, 0x303E),   // CJK radicals, punctuation
        (0x3041, 0x33FF),   // kana, CJK compatibility
        (0x3400, 0x4DBF),   // CJK extension A
        (0x4E00, 0x9FFF),   // CJK unified
        (0xA000, 0xA4CF),   // Yi
        (0xA960, 0xA97F),   // Hangul Jamo extended A
        (0xAC00, 0xD7A3),   // Hangul syllables
        (0xF900, 0xFAFF),   // CJK compatibility ideographs
        (0xFE10, 0xFE19),   // vertical forms
        (0xFE30, 0xFE6F),   // CJK compatibility forms
        (0xFF00, 0xFF60),   // fullwidth forms
        (0xFFE0, 0xFFE6),
        (0x16FE0, 0x18CFF), // Tangut, Khitan
        (0x1AFF0, 0x1B2FF), // kana supplement and extensions
        (0x1F004, 0x1F004),
        (0x1F0CF, 0x1F0CF),
        (0x1F18E, 0x1F18E),
        (0x1F191, 0x1F19A),
        (0x1F200, 0x1F251),
        (0x1F300, 0x1F64F), // pictographs, emoticons
        (0x1F680, 0x1F6FF), // transport
        (0x1F7E0, 0x1F7EB),
        (0x1F90C, 0x1F9FF), // supplemental symbols
        (0x1FA70, 0x1FAFF), // symbols extended A
        (0x20000, 0x3FFFD), // CJK extensions B onwards
    ];
    let hit = |t: &[(u32, u32)]| {
        t.binary_search_by(|&(lo, hi)| {
            if hi < u {
                std::cmp::Ordering::Less
            } else if lo > u {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
    };
    if hit(ZERO) {
        0
    } else if hit(WIDE) {
        2
    } else {
        1
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn t(md: &str) -> Table {
        Table::parse(&md.lines().collect::<Vec<_>>()).unwrap()
    }

    #[test]
    fn round_trip_aligned() {
        let tb = t("|Name|Qty|\n|:-|-:|\n|apple|2|\n|kiwi fruit|12|");
        assert_eq!(
            tb.to_markdown(),
            "| Name       | Qty |\n\
             | ---------- | --: |\n\
             | apple      |   2 |\n\
             | kiwi fruit |  12 |"
        );
        // Ragged rows are padded; center alignment keeps its colons.
        let tb = t("| a | b |\n|:-:|---|\n| 1 |");
        assert_eq!(tb.rows[1], ["1", ""]);
        assert_eq!(tb.to_markdown(), "|  a  | b   |\n| :-: | --- |\n|  1  |     |");
    }

    #[test]
    fn rows_and_columns() {
        let mut tb = t("| h1 | h2 |\n|---|---|\n| a | b |\n| c | d |");
        tb.insert_row(1);
        assert_eq!(tb.rows[1], ["", ""]);
        assert!(tb.delete_row(1));
        assert!(!tb.delete_row(0), "header stays");
        assert!(tb.move_row(2, 1));
        assert_eq!(tb.rows[1], ["c", "d"]);
        assert!(!tb.move_row(1, 0), "can't move above the header");
        tb.insert_col(1);
        assert_eq!(tb.rows[0], ["h1", "", "h2"]);
        assert!(tb.move_col(0, 2));
        assert_eq!(tb.rows[0], ["", "h2", "h1"]);
        assert!(tb.delete_col(0));
        assert!(tb.delete_col(0));
        assert!(!tb.delete_col(0), "last column stays");
        assert_eq!(tb.to_markdown(), "| h1  |\n| --- |\n| c   |\n| a   |");
    }

    #[test]
    fn cells_escape_pipes() {
        let mut tb = t("| a |\n|---|\n| x |");
        tb.set_cell(1, 0, " a|b \\| c\nd ");
        assert_eq!(tb.rows[1][0], "a\\|b \\| c d");
        // Escaped pipes survive a round trip.
        let again = t(&tb.to_markdown());
        assert_eq!(again.rows[1][0], "a\\|b \\| c d");
    }

    #[test]
    fn wide_characters_align() {
        assert_eq!(display_width("abc"), 3);
        assert_eq!(display_width("日本"), 4);
        assert_eq!(display_width("❌ no"), 5);
        assert_eq!(display_width("👍🏽"), 2); // emoji + skin tone
        assert_eq!(display_width("é"), 1); // e + combining acute
        let md = t("| a | b |\n|---|---|\n| 日本語 | 😀 |\n| x | y |").to_markdown();
        let lines: Vec<&str> = md.lines().collect();
        let w: Vec<usize> = lines.iter().map(|l| display_width(l)).collect();
        assert!(w.iter().all(|&x| x == w[0]), "{md}\n{w:?}");
    }
}
