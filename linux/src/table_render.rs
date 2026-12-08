//! Drawing markdown tables as tables.
//!
//! While the cursor is outside a table, the editor shrinks the table's text
//! to nothing and gives each row line a fixed height (tags `table-hide` and
//! `table-row`). `NoteView` then draws the cells into those rows, so the
//! table always sits exactly where its lines are; nothing has to be kept in
//! sync with the text.
//!
//! Layouts are cached by table text, font and width, so scrolling only
//! draws.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, pango};
use jotdown_core::markdown::{self, Align, Style};

/// Horizontal padding inside a cell, and vertical padding of a row (px).
pub const PAD_X: f32 = 12.0;
pub const PAD_Y: i32 = 7;
const MIN_COL: f32 = 48.0;

pub struct Cell {
    pub layout: pango::Layout,
}

pub struct TableLayout {
    /// (x offset from the text column's left edge, width) per column.
    pub cols: Vec<(f32, f32)>,
    /// One entry per line of the table; `None` for the delimiter row.
    pub rows: Vec<Option<Vec<Cell>>>,
    pub width: f32,
}

impl TableLayout {
    /// Column under `x` (relative to the text column's left edge).
    pub fn column_at(&self, x: f32) -> Option<usize> {
        self.cols.iter().position(|&(cx, w)| x >= cx && x < cx + w)
    }
}

thread_local! {
    static CACHE: RefCell<HashMap<u64, Rc<TableLayout>>> = RefCell::new(HashMap::new());
}

fn attrs_for(spans: &[markdown::Span], header: bool, accent: &gdk::RGBA) -> pango::AttrList {
    let list = pango::AttrList::new();
    let add = |mut a: pango::Attribute, r: &Range<usize>| {
        a.set_start_index(r.start as u32);
        a.set_end_index(r.end as u32);
        list.insert(a);
    };
    if header {
        add(pango::AttrInt::new_weight(pango::Weight::Bold).into(), &(0..usize::MAX));
    }
    let to16 = |v: f32| (v * 65535.0) as u16;
    for s in spans {
        let r = &s.range;
        match s.style {
            Style::Strong => add(pango::AttrInt::new_weight(pango::Weight::Bold).into(), r),
            Style::Emphasis | Style::Image => {
                add(pango::AttrInt::new_style(pango::Style::Italic).into(), r)
            }
            Style::Strike => add(pango::AttrInt::new_strikethrough(true).into(), r),
            Style::Code => {
                add(pango::AttrString::new_family("monospace").into(), r);
                add(pango::AttrFloat::new_scale(0.92).into(), r);
            }
            Style::Link => {
                add(
                    pango::AttrColor::new_foreground(
                        to16(accent.red()),
                        to16(accent.green()),
                        to16(accent.blue()),
                    )
                    .into(),
                    r,
                );
                add(pango::AttrInt::new_underline(pango::Underline::Single).into(), r);
            }
            _ => {}
        }
    }
    list
}

/// Layout for the table made of `lines` (its source lines, delimiter row
/// second), fitting `avail` px.
pub fn layout(view: &gtk::TextView, lines: &[String], avail: f32, accent: &gdk::RGBA) -> Rc<TableLayout> {
    let font = view.pango_context().font_description().map(|f| f.to_string());
    let mut h = DefaultHasher::new();
    (lines, avail as i32, &font, accent.to_string()).hash(&mut h);
    let key = h.finish();
    if let Some(l) = CACHE.with(|c| c.borrow().get(&key).cloned()) {
        return l;
    }

    let aligns = lines.get(1).map(|d| markdown::table_aligns(d)).unwrap_or_default();
    let mut rows: Vec<Option<Vec<Cell>>> = Vec::with_capacity(lines.len());
    let mut natural: Vec<f32> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if i == 1 {
            rows.push(None);
            continue;
        }
        let cells: Vec<Cell> = markdown::table_cells(line)
            .into_iter()
            .map(|r| {
                let (text, spans) = markdown::render_inline(&line[r.clone()]);
                let layout = view.create_pango_layout(Some(&text));
                layout.set_attributes(Some(&attrs_for(&spans, i == 0, accent)));
                Cell { layout }
            })
            .collect();
        for (c, cell) in cells.iter().enumerate() {
            let w = cell.layout.pixel_size().0 as f32 + 2.0 * PAD_X;
            if natural.len() <= c {
                natural.push(MIN_COL);
            }
            natural[c] = natural[c].max(w);
        }
        rows.push(Some(cells));
    }

    // Shrink to fit: take width from columns wider than the average first.
    let total: f32 = natural.iter().sum();
    let mut widths = natural.clone();
    if total > avail && !widths.is_empty() {
        let fair = avail / widths.len() as f32;
        let small: f32 = widths.iter().filter(|&&w| w <= fair).sum();
        let big: f32 = widths.iter().filter(|&&w| w > fair).sum();
        let room = (avail - small).max(0.0);
        for w in &mut widths {
            if *w > fair {
                *w = (*w * room / big).max(MIN_COL);
            }
        }
    }
    let mut cols = Vec::with_capacity(widths.len());
    let mut x = 0.0;
    for &w in &widths {
        cols.push((x, w));
        x += w;
    }
    for row in rows.iter().flatten() {
        for (c, cell) in row.iter().enumerate() {
            let Some(&(_, w)) = cols.get(c) else { continue };
            cell.layout
                .set_width(((w - 2.0 * PAD_X).max(1.0) * pango::SCALE as f32) as i32);
            cell.layout.set_ellipsize(pango::EllipsizeMode::End);
            cell.layout.set_alignment(match aligns.get(c) {
                Some(Align::Center) => pango::Alignment::Center,
                Some(Align::Right) => pango::Alignment::Right,
                _ => pango::Alignment::Left,
            });
        }
    }

    let table = Rc::new(TableLayout {
        cols,
        rows,
        width: x,
    });
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() > 64 {
            c.clear();
        }
        c.insert(key, table.clone());
    });
    table
}

/// The drawn extent (y, height) of a table row line: its line range minus
/// the spacing reserved after the table's last row.
pub fn row_extent(view: &gtk::TextView, line: &gtk::TextIter) -> (i32, i32) {
    let (y, h) = view.line_yrange(line);
    let after = view
        .buffer()
        .tag_table()
        .lookup("table-last")
        .filter(|t| line.has_tag(t))
        .map_or(0, |t| t.pixels_below_lines());
    (y, h - after)
}

/// Row height for the view's current font.
pub fn row_height(view: &gtk::TextView) -> i32 {
    view.create_pango_layout(Some("Ag")).pixel_size().1 + 2 * PAD_Y
}

/// Source lines of the rendered table containing `line`, and its first line.
pub fn table_lines(view: &gtk::TextView, hide: &gtk::TextTag, line: &gtk::TextIter) -> (i32, Vec<String>) {
    let buffer = view.buffer();
    let has = |l: i32| buffer.iter_at_line(l).is_some_and(|i| i.has_tag(hide));
    let mut first = line.line();
    while first > 0 && has(first - 1) {
        first -= 1;
    }
    let mut lines = Vec::new();
    let mut l = first;
    while has(l) {
        let Some(s) = buffer.iter_at_line(l) else { break };
        let mut e = s;
        if !e.ends_line() {
            e.forward_to_line_end();
        }
        lines.push(buffer.text(&s, &e, true).to_string());
        l += 1;
    }
    (first, lines)
}

pub struct Colors {
    pub fg: gdk::RGBA,
}

/// Draw row `index` of `table` (buffer coordinates; `left` is the text
/// column's left edge, the row spans y..y+h).
#[allow(clippy::too_many_arguments)]
pub fn draw_row(
    s: &gtk::Snapshot,
    table: &TableLayout,
    index: usize,
    last: bool,
    left: f32,
    y: f32,
    h: f32,
    c: &Colors,
) {
    let line = |alpha: f32| {
        let mut col = c.fg;
        col.set_alpha(alpha);
        col
    };
    let rect = |x: f32, y: f32, w: f32, h: f32| gtk::graphene::Rect::new(x, y, w, h);
    let Some(Some(cells)) = table.rows.get(index) else {
        return; // delimiter row: drawn as the header's bottom border
    };
    let width = table.width;
    if index == 0 {
        s.append_color(&line(0.06), &rect(left, y, width, h));
        s.append_color(&line(0.14), &rect(left, y, width, 1.0));
    }
    // Bottom border (stronger under the header), and side/column lines.
    let bottom_alpha = if index == 0 { 0.28 } else if last { 0.14 } else { 0.09 };
    s.append_color(&line(bottom_alpha), &rect(left, y + h - 1.0, width, 1.0));
    s.append_color(&line(0.14), &rect(left, y, 1.0, h));
    for &(x, w) in &table.cols {
        let edge = x + w;
        let alpha = if (edge - width).abs() < 0.5 { 0.14 } else { 0.08 };
        s.append_color(&line(alpha), &rect(left + edge - 1.0, y, 1.0, h));
    }
    for (cell, &(x, _)) in cells.iter().zip(&table.cols) {
        let th = cell.layout.pixel_size().1 as f32;
        s.save();
        s.translate(&gtk::graphene::Point::new(left + x + PAD_X, y + (h - th) / 2.0));
        s.append_layout(&cell.layout, &c.fg);
        s.restore();
    }
}
