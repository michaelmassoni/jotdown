//! Editing drawn tables in place: a cell editor over the clicked cell (Tab,
//! Shift+Tab, Enter, arrows), a right-click menu for rows and columns, and
//! drag grips to reorder them. Every change rewrites the table's markdown
//! aligned (`jotdown_core::table`), as one undo step.

use std::cell::{Cell, OnceCell};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use jotdown_core::table::Table;

use super::Editor;
use crate::note_view::{TableDrop, col_grip_rect, row_grip_rect};
use crate::table_render::{self, TableLayout};

/// A cell by table (first line) and model position (row 0 = header,
/// rows 1.. = body; the delimiter line isn't a row).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CellRef {
    pub first: i32,
    pub row: usize,
    pub col: usize,
}

#[derive(Clone, Copy, Debug)]
enum Drag {
    Row { first: i32, from: usize },
    Col { first: i32, from: usize },
}

#[derive(Default)]
pub(super) struct TableUi {
    entry: OnceCell<gtk::Entry>,
    editing: Cell<Option<CellRef>>,
    /// Set while switching cells, so the focus leaving the entry doesn't
    /// close it.
    switching: Cell<bool>,
    menu: OnceCell<gtk::PopoverMenu>,
    actions: OnceCell<gio::SimpleActionGroup>,
    menu_target: Cell<Option<CellRef>>,
    drag: Cell<Option<Drag>>,
    /// The pointer cursor last set over the view.
    cursor: Cell<&'static str>,
}

impl TableUi {
    /// Remember `name` as the view's cursor; true if it changed.
    pub(super) fn set_cursor(&self, name: &'static str) -> bool {
        self.cursor.replace(name) != name
    }
}

/// What's under a point of a drawn table.
struct Hit {
    first: i32,
    /// Line within the table (0 header, 1 delimiter, 2.. body).
    idx: usize,
    col: Option<usize>,
    layout: Rc<TableLayout>,
    /// Buffer coordinates of the point, and of the row's line.
    bx: f32,
    by: f32,
    left: f32,
    y: f32,
    h: f32,
}

fn model_row(idx: usize) -> Option<usize> {
    match idx {
        0 => Some(0),
        1 => None,
        i => Some(i - 1),
    }
}

fn line_idx(row: usize) -> usize {
    if row == 0 { 0 } else { row + 1 }
}

/// Where body row `from` ends up when dropped before table line `before`.
fn row_drop_to(from: usize, before: usize) -> usize {
    let b = before - 1; // line index -> row
    if b > from { b - 1 } else { b }
}

/// Where column `from` ends up when dropped before column `before`.
fn col_drop_to(from: usize, before: usize) -> usize {
    if before > from { before - 1 } else { before }
}

impl Editor {
    fn table_ui(&self) -> &TableUi {
        &self.table_ui
    }

    /// The drawn table at widget point (x, y), if any.
    fn table_hit(&self, x: f64, y: f64) -> Option<Hit> {
        let (bx, by) =
            self.view
                .window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
        let (line, _) = self.view.line_at_y(by);
        if !line.has_tag(&self.tags.table_hide) {
            return None;
        }
        let (first, lines) =
            table_render::table_lines(self.view.upcast_ref(), &self.tags.table_hide, &line);
        let accent = self.tags.link.foreground_rgba().unwrap_or(gdk::RGBA::BLUE);
        let layout = table_render::layout(
            self.view.upcast_ref(),
            &lines,
            self.view.text_width() as f32,
            &accent,
        );
        let left = self.view.iter_location(&line).x() as f32;
        let (ly, lh) = table_render::row_extent(self.view.upcast_ref(), &line);
        Some(Hit {
            first,
            idx: (line.line() - first) as usize,
            col: layout.column_at(bx as f32 - left),
            layout,
            bx: bx as f32,
            by: by as f32,
            left,
            y: ly as f32,
            h: lh as f32,
        })
    }

    pub(super) fn table_size(&self, first: i32) -> Option<(usize, usize)> {
        let (a, z) = self.table_block(first)?;
        let lines: Vec<String> = (a..=z).map(|l| self.line_text(l)).collect();
        let t = Table::parse(&lines)?;
        Some((t.rows.len(), t.cols()))
    }

    /// Apply `f` to the table starting at line `first` and rewrite its
    /// markdown (aligned) as one undo step. Returns false if nothing changed.
    pub(super) fn edit_table(&self, first: i32, f: impl FnOnce(&mut Table) -> bool) -> bool {
        let Some((a, z)) = self.table_block(first) else {
            return false;
        };
        let lines: Vec<String> = (a..=z).map(|l| self.line_text(l)).collect();
        let Some(mut t) = Table::parse(&lines) else {
            return false;
        };
        if !f(&mut t) {
            return false;
        }
        let md = t.to_markdown();
        if md == lines.join("\n") {
            return false;
        }
        let b = &self.buffer;
        let (Some(mut s), Some((_, mut e))) = (b.iter_at_line(a), self.line_bounds(z)) else {
            return false;
        };
        b.begin_user_action();
        b.delete(&mut s, &mut e);
        b.insert(&mut s, &md);
        b.end_user_action();
        self.restyle_pending();
        true
    }

    // ------------------------------------------------------ cell editor ----

    fn cell_entry(self: &Rc<Self>) -> &gtk::Entry {
        self.table_ui().entry.get_or_init(|| {
            let entry = gtk::Entry::builder()
                .css_classes(["table-cell-editor"])
                .visible(false)
                .build();
            self.view.add_overlay(&entry, 0, 0);
            let keys = gtk::EventControllerKey::new();
            keys.set_propagation_phase(gtk::PropagationPhase::Capture);
            let w = Rc::downgrade(self);
            keys.connect_key_pressed(move |_, key, _, mods| {
                let Some(ed) = w.upgrade() else {
                    return glib::Propagation::Proceed;
                };
                let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
                let step = match key {
                    gdk::Key::Tab | gdk::Key::KP_Tab if !shift => Some(Step::Next),
                    gdk::Key::ISO_Left_Tab | gdk::Key::Tab | gdk::Key::KP_Tab => Some(Step::Prev),
                    gdk::Key::Return | gdk::Key::KP_Enter => Some(Step::Down { add: true }),
                    gdk::Key::Down => Some(Step::Down { add: false }),
                    gdk::Key::Up => Some(Step::Up),
                    gdk::Key::Escape => Some(Step::Close),
                    _ => None,
                };
                match step {
                    Some(s) => {
                        ed.cell_step(s);
                        glib::Propagation::Stop
                    }
                    None => glib::Propagation::Proceed,
                }
            });
            entry.add_controller(keys);
            let focus = gtk::EventControllerFocus::new();
            let w = Rc::downgrade(self);
            focus.connect_leave(move |_| {
                if let Some(ed) = w.upgrade()
                    && !ed.table_ui().switching.get()
                {
                    // Leave the cell after this event: closing now would
                    // move focus again from inside a focus change.
                    glib::idle_add_local_once(move || {
                        if !ed.table_ui().switching.get() && !ed.cell_entry_focused() {
                            ed.close_cell(false);
                        }
                    });
                }
            });
            entry.add_controller(focus);
            entry
        })
    }

    fn cell_entry_focused(&self) -> bool {
        self.table_ui().entry.get().is_some_and(|e| e.has_focus() || e.first_child().is_some_and(|c| c.has_focus()))
    }

    /// The table cell being edited, if any.
    pub(super) fn editing_cell(&self) -> Option<CellRef> {
        self.table_ui().editing.get()
    }

    /// Open the cell editor over cell `c` of a drawn table.
    pub(super) fn open_cell(self: &Rc<Self>, c: CellRef) -> bool {
        let Some((a, z)) = self.table_block(c.first) else {
            return false;
        };
        let lines: Vec<String> = (a..=z).map(|l| self.line_text(l)).collect();
        let Some(t) = Table::parse(&lines) else { return false };
        let Some(text) = t.rows.get(c.row).and_then(|r| r.get(c.col)) else {
            return false;
        };
        let Some(line) = self.buffer.iter_at_line(c.first + line_idx(c.row) as i32) else {
            return false;
        };
        if !line.has_tag(&self.tags.table_hide) {
            return false; // shown as markdown (cursor inside)
        }
        let (_, tlines) =
            table_render::table_lines(self.view.upcast_ref(), &self.tags.table_hide, &line);
        let accent = self.tags.link.foreground_rgba().unwrap_or(gdk::RGBA::BLUE);
        let layout = table_render::layout(
            self.view.upcast_ref(),
            &tlines,
            self.view.text_width() as f32,
            &accent,
        );
        let Some(&(cx, cw)) = layout.cols.get(c.col) else {
            return false;
        };
        let left = self.view.iter_location(&line).x();
        let (y, h) = table_render::row_extent(self.view.upcast_ref(), &line);
        let entry = self.cell_entry().clone();
        self.table_ui().switching.set(true);
        self.table_ui().editing.set(Some(c));
        entry.set_text(text);
        let header = t.rows.first().and_then(|h| h.get(c.col)).filter(|h| !h.is_empty());
        let name = match (c.row, header) {
            (0, _) => format!("Table header, column {}", c.col + 1),
            (r, Some(h)) => format!("Table cell, row {r}, column {} ({h})", c.col + 1),
            (r, None) => format!("Table cell, row {r}, column {}", c.col + 1),
        };
        entry.update_property(&[gtk::accessible::Property::Label(&name)]);
        entry.set_size_request(cw.round() as i32, h);
        self.view.move_overlay(&entry, left + cx.round() as i32, y);
        entry.set_visible(true);
        entry.grab_focus();
        entry.set_position(-1);
        self.table_ui().switching.set(false);
        true
    }

    /// Save the cell editor's text into the table.
    fn commit_cell(&self) {
        let (Some(c), Some(entry)) = (self.editing_cell(), self.table_ui().entry.get()) else {
            return;
        };
        let text = entry.text();
        self.edit_table(c.first, |t| {
            let before = t.rows.get(c.row).and_then(|r| r.get(c.col)).cloned();
            t.set_cell(c.row, c.col, &text);
            t.rows.get(c.row).and_then(|r| r.get(c.col)).cloned() != before
        });
    }

    /// Close the cell editor, saving its text unless `discard`.
    pub(super) fn close_cell(&self, discard: bool) {
        if self.editing_cell().is_none() {
            return;
        }
        if !discard {
            self.commit_cell();
        }
        self.table_ui().editing.set(None);
        if let Some(e) = self.table_ui().entry.get() {
            e.set_visible(false);
        }
        self.view.grab_focus();
    }

    fn cell_step(self: &Rc<Self>, step: Step) {
        let Some(c) = self.editing_cell() else { return };
        self.table_ui().switching.set(true);
        self.commit_cell();
        let Some((rows, cols)) = self.table_size(c.first) else {
            self.table_ui().switching.set(false);
            return self.close_cell(true);
        };
        let next = match step {
            Step::Close => None,
            Step::Next if c.col + 1 < cols => Some((c.row, c.col + 1)),
            Step::Next | Step::Down { add: true } if c.row + 1 >= rows => {
                self.edit_table(c.first, |t| {
                    t.insert_row(rows);
                    true
                });
                Some((rows, if matches!(step, Step::Next) { 0 } else { c.col }))
            }
            Step::Next => Some((c.row + 1, 0)),
            Step::Prev if c.col > 0 => Some((c.row, c.col - 1)),
            Step::Prev if c.row > 0 => Some((c.row - 1, cols - 1)),
            Step::Prev => Some((c.row, c.col)),
            Step::Down { .. } if c.row + 1 < rows => Some((c.row + 1, c.col)),
            Step::Down { .. } => Some((c.row, c.col)),
            Step::Up => Some((c.row.saturating_sub(1), c.col)),
        };
        self.table_ui().switching.set(false);
        match next {
            Some((row, col)) => {
                if !self.open_cell(CellRef { first: c.first, row, col }) {
                    self.close_cell(true);
                }
            }
            None => self.close_cell(true), // already saved
        }
    }

    /// Click on a drawn table cell: edit it. Grips are left to the drag.
    pub(super) fn click_table_cell(self: &Rc<Self>, x: f64, y: f64) -> bool {
        let Some(hit) = self.table_hit(x, y) else {
            return false;
        };
        if self.on_grip(&hit).is_some() {
            return false;
        }
        let (Some(row), Some(col)) = (model_row(hit.idx), hit.col) else {
            // Delimiter line or beside the table: swallow the click so it
            // doesn't drop the cursor into the table's markdown.
            return true;
        };
        self.close_cell(false);
        self.open_cell(CellRef { first: hit.first, row, col })
    }

    /// Ctrl+Enter inside a table's markdown: edit the cell at the cursor in
    /// the drawn table (the cursor moves just outside the table so it's
    /// drawn again). Keyboard access to table editing.
    pub(super) fn edit_cell_at_cursor(self: &Rc<Self>) -> bool {
        let line = self.cursor_line();
        let Some((a, z)) = self.table_block(line) else {
            return false;
        };
        let text = self.line_text(line);
        let b = &self.buffer;
        let byte = b.iter_at_mark(&b.get_insert()).line_index() as usize;
        let cells = jotdown_core::markdown::table_cells(&text);
        let col = cells.iter().rposition(|r| r.start <= byte).unwrap_or(0);
        let row = model_row((line - a) as usize).unwrap_or(1);
        // Park the cursor on the line after the table (or before it).
        let outside = if z + 1 < b.line_count() {
            b.iter_at_line(z + 1)
        } else if a > 0 {
            self.line_bounds(a - 1).map(|(_, e)| e)
        } else {
            None
        };
        let Some(outside) = outside else { return false };
        b.place_cursor(&outside);
        self.open_cell(CellRef { first: a, row, col })
    }

    /// Put the cursor in the markdown of cell `c` (the table then shows as
    /// text).
    fn edit_cell_as_markdown(&self, c: CellRef) {
        let line = c.first + line_idx(c.row) as i32;
        let text = self.line_text(line);
        let r = jotdown_core::markdown::table_cells(&text).get(c.col).cloned();
        let at = r
            .and_then(|r| self.buffer.iter_at_line_index(line, r.end as i32))
            .or_else(|| self.line_bounds(line).map(|(_, e)| e));
        if let Some(at) = at {
            self.view.grab_focus();
            self.buffer.place_cursor(&at);
        }
    }

    // ---------------------------------------------------- context menu ----

    /// Right-click on a drawn table: the row/column menu.
    pub(super) fn table_menu_at(self: &Rc<Self>, x: f64, y: f64) -> bool {
        let Some(hit) = self.table_hit(x, y) else {
            return false;
        };
        let (Some(row), Some(col)) = (model_row(hit.idx), hit.col) else {
            return true;
        };
        let Some((rows, cols)) = self.table_size(hit.first) else {
            return false;
        };
        self.close_cell(false);
        let c = CellRef { first: hit.first, row, col };
        self.table_ui().menu_target.set(Some(c));
        let group = self.table_actions();
        let enable = |name: &str, on: bool| {
            if let Some(a) = group.lookup_action(name).and_downcast::<gio::SimpleAction>() {
                a.set_enabled(on);
            }
        };
        enable("row-above", row > 0);
        enable("row-up", row > 1);
        enable("row-down", row > 0 && row + 1 < rows);
        enable("row-delete", row > 0);
        enable("col-move-left", col > 0);
        enable("col-move-right", col + 1 < cols);
        enable("col-delete", cols > 1);
        let menu = self.table_menu();
        menu.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        menu.popup();
        true
    }

    fn table_menu(&self) -> &gtk::PopoverMenu {
        self.table_ui().menu.get_or_init(|| {
            let m = gio::Menu::new();
            let section = |items: &[(&str, &str)]| {
                let s = gio::Menu::new();
                for (label, action) in items {
                    s.append(Some(label), Some(&format!("table.{action}")));
                }
                m.append_section(None, &s);
            };
            section(&[
                ("Add Row Above", "row-above"),
                ("Add Row Below", "row-below"),
                ("Add Column Left", "col-left"),
                ("Add Column Right", "col-right"),
            ]);
            section(&[
                ("Move Row Up", "row-up"),
                ("Move Row Down", "row-down"),
                ("Move Column Left", "col-move-left"),
                ("Move Column Right", "col-move-right"),
            ]);
            section(&[("Delete Row", "row-delete"), ("Delete Column", "col-delete")]);
            section(&[("Edit as Markdown", "markdown")]);
            let p = gtk::PopoverMenu::from_model(Some(&m));
            p.set_has_arrow(false);
            p.set_position(gtk::PositionType::Bottom);
            p.set_halign(gtk::Align::Start);
            self.view.adopt_popover(p.upcast_ref());
            p
        })
    }

    fn table_actions(self: &Rc<Self>) -> gio::SimpleActionGroup {
        if let Some(g) = self.table_ui().actions.get() {
            return g.clone();
        }
        let group = gio::SimpleActionGroup::new();
        let _ = self.table_ui().actions.set(group.clone());
        type Op = fn(&Editor, CellRef);
        let ops: [(&str, Op); 11] = [
            ("row-above", |ed, c| ed.table_op(c, |t| (t.insert_row(c.row), true).1)),
            ("row-below", |ed, c| ed.table_op(c, |t| (t.insert_row(c.row + 1), true).1)),
            ("col-left", |ed, c| ed.table_op(c, |t| (t.insert_col(c.col), true).1)),
            ("col-right", |ed, c| ed.table_op(c, |t| (t.insert_col(c.col + 1), true).1)),
            ("row-up", |ed, c| ed.table_op(c, |t| t.move_row(c.row, c.row - 1))),
            ("row-down", |ed, c| ed.table_op(c, |t| t.move_row(c.row, c.row + 1))),
            ("col-move-left", |ed, c| ed.table_op(c, |t| t.move_col(c.col, c.col - 1))),
            ("col-move-right", |ed, c| ed.table_op(c, |t| t.move_col(c.col, c.col + 1))),
            ("row-delete", |ed, c| ed.table_op(c, |t| t.delete_row(c.row))),
            ("col-delete", |ed, c| ed.table_op(c, |t| t.delete_col(c.col))),
            ("markdown", |ed, c| ed.edit_cell_as_markdown(c)),
        ];
        for (name, op) in ops {
            let a = gio::SimpleAction::new(name, None);
            let w = Rc::downgrade(self);
            a.connect_activate(move |_, _| {
                if let Some(ed) = w.upgrade()
                    && let Some(c) = ed.table_ui().menu_target.get()
                {
                    op(&ed, c);
                }
            });
            group.add_action(&a);
        }
        self.view.insert_action_group("table", Some(&group));
        group
    }

    fn table_op(&self, c: CellRef, f: impl FnOnce(&mut Table) -> bool) {
        self.edit_table(c.first, f);
    }

    // ----------------------------------------------------- drag grips ----

    /// Which grip (if any) the hit is on: a body row's or a column's.
    fn on_grip(&self, hit: &Hit) -> Option<Drag> {
        let (hf, hidx, hcol) = self.view.imp_table_hover()?;
        if hf != hit.first {
            return None;
        }
        let inside = |r: gtk::graphene::Rect| {
            hit.bx >= r.x() - 2.0
                && hit.bx <= r.x() + r.width() + 2.0
                && hit.by >= r.y() - 2.0
                && hit.by <= r.y() + r.height() + 2.0
        };
        if hit.idx == hidx && hit.idx >= 2 && inside(row_grip_rect(hit.left, hit.y, hit.h)) {
            return Some(Drag::Row { first: hit.first, from: hit.idx - 1 });
        }
        if hit.idx == 0
            && let Some(&col) = hit.layout.cols.get(hcol)
            && inside(col_grip_rect(hit.left, col, hit.y))
        {
            return Some(Drag::Col { first: hit.first, from: hcol });
        }
        None
    }

    /// Pointer motion: remember the hovered table row and column (for the
    /// grips). Returns true if the pointer is on a grip.
    pub(super) fn table_hover(&self, pos: Option<(f64, f64)>) -> bool {
        if self.table_ui().drag.get().is_some() {
            return true;
        }
        let hit = pos.and_then(|(x, y)| {
            // The row grip is left of the table: look up the row by y only.
            self.table_hit(x, y).or_else(|| self.table_hit(x + 40.0, y))
        });
        let hover = hit.as_ref().map(|h| {
            let prev = self.view.imp_table_hover().filter(|p| p.0 == h.first);
            (h.first, h.idx, h.col.or(prev.map(|p| p.2)).unwrap_or(0))
        });
        if self.view.imp_table_hover() != hover {
            self.view.set_table_hover(hover);
        }
        hit.as_ref().and_then(|h| self.on_grip(h)).is_some()
    }

    pub(super) fn table_drag_begin(&self, x: f64, y: f64) -> bool {
        let Some(hit) = self.table_hit(x, y).or_else(|| self.table_hit(x + 40.0, y)) else {
            return false;
        };
        let Some(drag) = self.on_grip(&hit) else {
            return false;
        };
        self.close_cell(false);
        self.table_ui().drag.set(Some(drag));
        self.view.set_cursor_from_name(Some("grabbing"));
        true
    }

    /// Where the drag at widget point (x, y) would drop.
    fn drop_at(&self, x: f64, y: f64) -> Option<TableDrop> {
        let drag = self.table_ui().drag.get()?;
        let (bx, by) =
            self.view
                .window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
        match drag {
            Drag::Row { first, .. } => {
                let (rows, _) = self.table_size(first)?;
                let (line, _) = self.view.line_at_y(by);
                let (ly, lh) = table_render::row_extent(self.view.upcast_ref(), &line);
                let idx = (line.line() - first).clamp(2, rows as i32) as usize;
                let lower = by > ly + lh / 2 && line.line() - first >= 2;
                let before = if lower { idx + 1 } else { idx };
                Some(TableDrop::Row { first, before: before.clamp(2, rows + 1) })
            }
            Drag::Col { first, .. } => {
                let line = self.buffer.iter_at_line(first)?;
                let left = self.view.iter_location(&line).x() as f32;
                let (_, tlines) =
                    table_render::table_lines(self.view.upcast_ref(), &self.tags.table_hide, &line);
                let accent = self.tags.link.foreground_rgba().unwrap_or(gdk::RGBA::BLUE);
                let layout = table_render::layout(
                    self.view.upcast_ref(),
                    &tlines,
                    self.view.text_width() as f32,
                    &accent,
                );
                let x = bx as f32 - left;
                let before = layout
                    .cols
                    .iter()
                    .position(|&(cx, w)| x < cx + w / 2.0)
                    .unwrap_or(layout.cols.len());
                Some(TableDrop::Col { first, before })
            }
        }
    }

    pub(super) fn table_drag_update(&self, x: f64, y: f64) {
        let d = self.drop_at(x, y);
        if self.view.imp_table_drop() != d {
            self.view.set_table_drop(d);
        }
    }

    pub(super) fn table_drag_end(&self, x: f64, y: f64) {
        let drop = self.drop_at(x, y);
        let drag = self.table_ui().drag.take();
        self.view.set_table_drop(None);
        self.view.set_cursor_from_name(Some("text"));
        match (drag, drop) {
            (Some(Drag::Row { first, from }), Some(TableDrop::Row { before, .. })) => {
                self.edit_table(first, |t| t.move_row(from, row_drop_to(from, before)));
            }
            (Some(Drag::Col { first, from }), Some(TableDrop::Col { before, .. })) => {
                self.edit_table(first, |t| t.move_col(from, col_drop_to(from, before)));
            }
            _ => {}
        }
    }

    pub(super) fn table_dragging(&self) -> bool {
        self.table_ui().drag.get().is_some()
    }

    /// Debug (JOTDOWN_DEBUG_TABLE): open the cell editor (`cell`) or the
    /// row/column menu (`menu`) on the first body cell of the first table,
    /// with the grips showing.
    pub fn debug_table(self: &Rc<Self>, what: &str) {
        let mut it = self.buffer.start_iter();
        if !it.has_tag(&self.tags.table_hide)
            && !it.forward_to_tag_toggle(Some(&self.tags.table_hide))
        {
            return;
        }
        let first = it.line();
        let c = CellRef { first, row: 1, col: 0 };
        self.view.set_table_hover(Some((first, 2, 0)));
        match what {
            "menu" => {
                let line = self.buffer.iter_at_line(first + 2).unwrap_or(it);
                let x = self.view.iter_location(&line).x();
                let (y, h) = table_render::row_extent(self.view.upcast_ref(), &line);
                let (x, y) = self.view.buffer_to_window_coords(
                    gtk::TextWindowType::Widget,
                    x + 20,
                    y + h / 2,
                );
                self.table_menu_at(x as f64, y as f64);
            }
            _ => {
                self.open_cell(c);
            }
        }
    }

    /// Right-click menu and drag grips on drawn tables. (A left click on a
    /// cell is handled with the other clicks in `connect_signals`.)
    pub(super) fn connect_table_signals(self: &Rc<Self>) {
        let menu = gtk::GestureClick::new();
        menu.set_button(gdk::BUTTON_SECONDARY);
        menu.set_propagation_phase(gtk::PropagationPhase::Capture);
        let w = Rc::downgrade(self);
        menu.connect_pressed(move |g, _, x, y| {
            if let Some(ed) = w.upgrade()
                && ed.table_menu_at(x, y)
            {
                g.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        self.view.add_controller(menu);

        let drag = gtk::GestureDrag::new();
        drag.set_button(gdk::BUTTON_PRIMARY);
        drag.set_propagation_phase(gtk::PropagationPhase::Capture);
        let w = Rc::downgrade(self);
        drag.connect_drag_begin(move |g, x, y| {
            let grabbed = w.upgrade().is_some_and(|ed| ed.table_drag_begin(x, y));
            g.set_state(if grabbed {
                gtk::EventSequenceState::Claimed
            } else {
                gtk::EventSequenceState::Denied
            });
        });
        let w = Rc::downgrade(self);
        drag.connect_drag_update(move |g, dx, dy| {
            if let (Some(ed), Some((x, y))) = (w.upgrade(), g.start_point()) {
                ed.table_drag_update(x + dx, y + dy);
            }
        });
        let w = Rc::downgrade(self);
        drag.connect_drag_end(move |g, dx, dy| {
            if let (Some(ed), Some((x, y))) = (w.upgrade(), g.start_point()) {
                ed.table_drag_end(x + dx, y + dy);
            }
        });
        self.view.add_controller(drag);
    }
}

#[derive(Clone, Copy)]
enum Step {
    Next,
    Prev,
    Down { add: bool },
    Up,
    Close,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settle() {
        let ctx = glib::MainContext::default();
        while ctx.iteration(false) {}
    }

    fn text(ed: &Editor) -> String {
        let b = &ed.buffer;
        b.text(&b.start_iter(), &b.end_iter(), true).to_string()
    }

    #[test]
    fn drop_positions() {
        // Rows: line index `before` (2 = first body line, rows+1 = end).
        assert_eq!(row_drop_to(1, 2), 1, "dropped where it was");
        assert_eq!(row_drop_to(1, 4), 2, "below the next row");
        assert_eq!(row_drop_to(3, 2), 1, "to the top");
        assert_eq!(row_drop_to(1, 5), 3, "to the end of 3 rows");
        // Columns: `before` 0..=cols.
        assert_eq!(col_drop_to(0, 2), 1);
        assert_eq!(col_drop_to(2, 0), 0);
        assert_eq!(col_drop_to(0, 3), 2);
    }

    const T: &str ="Intro\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\nEnd";

    #[test]
    fn cell_editor_and_row_ops() {
        gtk::test_synced(|| {
            let _ = adw::init();
            let ed = Editor::new();
            ed.load_text(T, 0);
            settle();
            assert!(ed.line_has(2, &ed.tags.table_hide), "drawn (cursor outside)");

            // Edit a body cell; Tab saves it and moves right.
            assert!(ed.open_cell(CellRef { first: 2, row: 1, col: 0 }));
            let entry = ed.table_ui.entry.get().unwrap().clone();
            assert_eq!(entry.text(), "1");
            entry.set_text("one | two");
            ed.cell_step(Step::Next);
            assert_eq!(ed.editing_cell(), Some(CellRef { first: 2, row: 1, col: 1 }));
            assert_eq!(
                text(&ed),
                "Intro\n\n| a          | b   |\n| ---------- | --- |\n| one \\| two | 2   |\n\nEnd"
            );
            // Tab from the last cell adds a row; Enter there adds another.
            ed.cell_step(Step::Next);
            assert_eq!(ed.editing_cell(), Some(CellRef { first: 2, row: 2, col: 0 }));
            entry.set_text("x");
            ed.cell_step(Step::Down { add: true });
            assert_eq!(ed.editing_cell(), Some(CellRef { first: 2, row: 3, col: 0 }));
            assert_eq!(ed.table_size(2), Some((4, 2)));
            // Shift+Tab at the start of a row goes to the previous row's end.
            ed.cell_step(Step::Prev);
            assert_eq!(ed.editing_cell(), Some(CellRef { first: 2, row: 2, col: 1 }));
            ed.cell_step(Step::Close);
            assert_eq!(ed.editing_cell(), None);
            // The whole edit is undoable step by step; the cursor never
            // entered the table, so it stays drawn.
            assert!(ed.line_has(2, &ed.tags.table_hide));

            // Menu operations.
            let c = CellRef { first: 2, row: 1, col: 0 };
            ed.table_op(c, |t| t.delete_col(c.col));
            ed.table_op(c, |t| t.delete_row(3));
            ed.table_op(c, |t| t.move_row(2, 1));
            assert_eq!(text(&ed), "Intro\n\n| b   |\n| --- |\n|     |\n| 2   |\n\nEnd");

            // Dragging row 2 to before table line 2 (the first body line).
            ed.edit_table(2, |t| t.move_row(2, row_drop_to(2, 2)));
            assert_eq!(text(&ed), "Intro\n\n| b   |\n| --- |\n| 2   |\n|     |\n\nEnd");

            // Keyboard: Ctrl+Enter in the table's markdown edits the cell at
            // the cursor, in the drawn table, with an accessible name.
            ed.close_cell(false);
            ed.load_text("Intro\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\nEnd", 0);
            settle();
            let line4 = ed.buffer.iter_at_line(4).unwrap().offset();
            ed.buffer.place_cursor(&ed.buffer.iter_at_offset(line4 + 6)); // in "2"
            settle();
            assert!(!ed.line_has(2, &ed.tags.table_hide), "markdown while inside");
            assert!(ed.edit_cell_at_cursor());
            assert_eq!(ed.editing_cell(), Some(CellRef { first: 2, row: 1, col: 1 }));
            assert_eq!(ed.cursor_line(), 5, "cursor parked after the table");
            ed.close_cell(true);

            // Loading another text closes the editor without saving into it.
            ed.open_cell(CellRef { first: 2, row: 0, col: 0 });
            ed.load_text("plain", 0);
            assert_eq!(ed.editing_cell(), None);
            assert_eq!(text(&ed), "plain");
        });
    }
}
