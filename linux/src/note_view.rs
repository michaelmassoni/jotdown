//! `NoteView`: a GtkTextView that
//! - keeps its text column centered with a readable maximum width, by
//!   adjusting its side margins on every resize (wrapping it in a clamp
//!   would break TextView's own scrolling/virtualization, which keeps big
//!   notes fast), and
//! - draws live-preview decorations under the text: task checkboxes,
//!   bullets, horizontal rules and quote bars. Only visible lines are
//!   visited, so cost doesn't grow with note size.
//!
//! The decorations are driven by tags the editor applies (looked up by name
//! in the tag table): `task`, `bullet`, `rule`, `quote`, `hidden`.

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};

/// Default maximum text column width in px (Preferences can change it),
/// and the minimum side margin.
pub const MAX_WIDTH: i32 = 760;
const MIN_MARGIN: i32 = 28;

mod imp {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    pub struct NoteView {
        /// Called (from an idle) when the text column's width changes.
        pub on_layout: RefCell<Option<Box<dyn Fn()>>>,
        pub last_width: std::cell::Cell<i32>,
        /// Popovers parented to the view; GTK needs them presented on every
        /// allocation and unparented on dispose.
        pub popovers: RefCell<Vec<gtk::Popover>>,
        /// Overlay that spans the text column (the Properties panel).
        pub header: RefCell<Option<gtk::Widget>>,
        /// Buffer offset of the task checkbox under the pointer (-1: none).
        pub hover_task: std::cell::Cell<i32>,
        /// Find-bar matches (char offsets, sorted) and the current one's index.
        pub matches: RefCell<Vec<(i32, i32)>>,
        pub current_match: std::cell::Cell<i32>,
        /// Texture and size to draw below an image line (set by Editor).
        pub image_source: RefCell<Option<super::ImageSource>>,
        /// Table under the pointer: (first line, line index, column), for
        /// the drag grips; and a drag's drop marker (see `TableDrop`).
        pub table_hover: std::cell::Cell<Option<(i32, usize, usize)>>,
        pub table_drop: std::cell::Cell<Option<super::TableDrop>>,
        /// Maximum text column width (0: `MAX_WIDTH`).
        pub max_width: std::cell::Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for NoteView {
        const NAME: &'static str = "JdNoteView";
        type Type = super::NoteView;
        type ParentType = gtk::TextView;
    }

    impl ObjectImpl for NoteView {
        fn dispose(&self) {
            for p in self.popovers.take() {
                p.unparent();
            }
        }
    }

    impl WidgetImpl for NoteView {
        fn measure(&self, o: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let (min, nat, mb, nb) = self.parent_measure(o, for_size);
            if o == gtk::Orientation::Horizontal {
                // Overlay children (the header) count towards TextView's
                // minimum width; the header follows our width instead.
                let min = min.min(2 * MIN_MARGIN + 120);
                return (min, nat.max(min), mb, nb);
            }
            (min, nat, mb, nb)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            let obj = self.obj();
            let max = match self.max_width.get() {
                0 => MAX_WIDTH,
                w => w,
            };
            let margin = ((width - max) / 2).max(MIN_MARGIN);
            if TextViewExt::left_margin(&*obj) != margin {
                TextViewExt::set_left_margin(&*obj, margin);
                TextViewExt::set_right_margin(&*obj, margin);
            }
            self.parent_size_allocate(width, height, baseline);
            for p in self.popovers.borrow().iter() {
                p.present();
            }
            // Resizing the header must wait until after this allocation
            // (changing a size request mid-allocation upsets GTK).
            let header_off = self
                .header
                .borrow()
                .as_ref()
                .is_some_and(|h| h.is_visible() && h.width_request() != (width - 2 * margin).max(100));
            if self.last_width.replace(width) != width || header_off {
                let w = obj.downgrade();
                glib::idle_add_local_once(move || {
                    let Some(v) = w.upgrade() else { return };
                    if let Some(h) = &*v.imp().header.borrow() {
                        h.set_size_request(v.text_width(), -1);
                    }
                    if let Some(f) = &*v.imp().on_layout.borrow() {
                        f();
                    }
                });
            }
        }
    }

    impl TextViewImpl for NoteView {
        fn snapshot_layer(&self, layer: gtk::TextViewLayer, snapshot: gtk::Snapshot) {
            self.parent_snapshot_layer(layer, snapshot.clone());
            if layer == gtk::TextViewLayer::BelowText {
                draw_matches(&self.obj(), &snapshot);
                draw_images(&self.obj(), &snapshot);
                draw_decorations(self.obj().upcast_ref(), &snapshot);
            }
        }
    }
}

glib::wrapper! {
    pub struct NoteView(ObjectSubclass<imp::NoteView>)
        @extends gtk::TextView, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Scrollable;
}

impl NoteView {
    pub fn new(buffer: &gtk::TextBuffer) -> Self {
        glib::Object::builder()
            .property("buffer", buffer)
            .property("wrap-mode", gtk::WrapMode::WordChar)
            .property("top-margin", 32)
            .property("bottom-margin", 200)
            .property("pixels-below-lines", 5)
            .property("pixels-inside-wrap", 2)
            .property("css-classes", vec!["note-view".to_string()])
            .build()
    }

    /// Call `f` after the view's width (and so the text column) changes.
    pub fn connect_layout(&self, f: impl Fn() + 'static) {
        *self.imp().on_layout.borrow_mut() = Some(Box::new(f));
    }

    /// Parent a popover to the view (presented on each allocation).
    pub fn adopt_popover(&self, p: &gtk::Popover) {
        p.set_parent(self);
        self.imp().popovers.borrow_mut().push(p.clone());
    }

    /// Add `w` as an overlay at the top of the text that is kept as wide as
    /// the text column.
    pub fn set_header(&self, w: &impl IsA<gtk::Widget>) {
        self.add_overlay(w, 0, 0);
        *self.imp().header.borrow_mut() = Some(w.clone().upcast());
    }

    pub fn popovers(&self) -> Vec<gtk::Popover> {
        self.imp().popovers.borrow().clone()
    }

    /// Set the hovered task checkbox; returns true if it changed.
    pub fn set_hover_task(&self, offset: Option<i32>) -> bool {
        let v = offset.unwrap_or(-1);
        if self.imp().hover_task.replace(v) == v {
            return false;
        }
        self.queue_draw();
        true
    }

    /// Width of the text column between the side margins.
    pub fn text_width(&self) -> i32 {
        let w = if self.width() > 0 { self.width() } else { 900 };
        (w - TextViewExt::left_margin(self) - TextViewExt::right_margin(self)).max(100)
    }

    /// Maximum width of the text column in px.
    pub fn set_max_width(&self, px: i32) {
        if self.imp().max_width.replace(px) != px {
            self.queue_resize();
        }
    }

    pub fn imp_table_hover(&self) -> Option<(i32, usize, usize)> {
        self.imp().table_hover.get()
    }

    pub fn set_table_hover(&self, h: Option<(i32, usize, usize)>) {
        self.imp().table_hover.set(h);
        self.queue_draw();
    }

    pub fn imp_table_drop(&self) -> Option<TableDrop> {
        self.imp().table_drop.get()
    }

    pub fn set_table_drop(&self, d: Option<TableDrop>) {
        self.imp().table_drop.set(d);
        self.queue_draw();
    }

    /// Set the find-bar highlights (sorted char ranges; `current` < 0: none).
    pub fn set_matches(&self, matches: Vec<(i32, i32)>, current: i32) {
        *self.imp().matches.borrow_mut() = matches;
        self.imp().current_match.set(current);
        self.queue_draw();
    }
}

/// Where a table row or column being dragged will land: before table line
/// `before` (a row drag), or before column `before` (a column drag).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TableDrop {
    Row { first: i32, before: usize },
    Col { first: i32, before: usize },
}

/// Size of the drag grips beside a hovered row and above a hovered column.
pub const GRIP: f32 = 16.0;

/// The row grip sits left of the table; the column grip in the top of the
/// header cell. Both are drawn while the pointer is over the table.
pub fn row_grip_rect(left: f32, y: f32, h: f32) -> graphene::Rect {
    rect(left - GRIP - 4.0, y + (h - GRIP) / 2.0, GRIP, GRIP)
}

pub fn col_grip_rect(left: f32, col: (f32, f32), y: f32) -> graphene::Rect {
    rect(left + col.0 + (col.1 - GRIP) / 2.0, y + 1.0, GRIP, 8.0)
}

/// Six dots in `r` (2 columns x 3 rows, or 3 x 2 when wide).
fn grip_dots(s: &gtk::Snapshot, r: &graphene::Rect, color: &gdk::RGBA) {
    let wide = r.width() > r.height();
    let (cols, rows) = if wide { (3, 2) } else { (2, 3) };
    let d = 2.5;
    let (sx, sy) = (r.width() / cols as f32, r.height() / rows as f32);
    for i in 0..cols {
        for j in 0..rows {
            let cx = r.x() + sx * (i as f32 + 0.5);
            let cy = r.y() + sy * (j as f32 + 0.5);
            fill_rounded(s, rect(cx - d / 2.0, cy - d / 2.0, d, d), d / 2.0, color);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_table_handles(
    view: &NoteView,
    s: &gtk::Snapshot,
    first: i32,
    idx: usize,
    t: &crate::table_render::TableLayout,
    left: f32,
    y: f32,
    h: f32,
    c: &Colors,
) {
    if let Some((hf, hidx, hcol)) = view.imp().table_hover.get()
        && hf == first
    {
        // Body rows can be dragged (not the header or delimiter).
        if idx == hidx && idx >= 2 {
            grip_dots(s, &row_grip_rect(left, y, h), &c.muted);
        }
        if idx == 0
            && let Some(&col) = t.cols.get(hcol)
        {
            grip_dots(s, &col_grip_rect(left, col, y), &c.muted);
        }
    }
    match view.imp().table_drop.get() {
        Some(TableDrop::Row { first: f, before }) if f == first => {
            // Marker at the top of line `before`, or the bottom of the last.
            if idx == before {
                s.append_color(&c.accent, &rect(left, y - 1.0, t.width, 3.0));
            } else if idx + 1 == before && idx + 1 == t.rows.len() {
                s.append_color(&c.accent, &rect(left, y + h - 2.0, t.width, 3.0));
            }
        }
        Some(TableDrop::Col { first: f, before }) if f == first && idx != 1 => {
            let x = t
                .cols
                .get(before)
                .map_or(t.width, |&(cx, _)| cx);
            s.append_color(&c.accent, &rect(left + x - 1.5, y, 3.0, h));
        }
        _ => {}
    }
}

pub type ImageSource =Box<dyn Fn(&gtk::TextIter) -> Option<(gdk::Texture, f32, f32)>>;

impl NoteView {
    /// Where `draw_images` gets the picture for an image line.
    pub fn set_image_source(
        &self,
        f: impl Fn(&gtk::TextIter) -> Option<(gdk::Texture, f32, f32)> + 'static,
    ) {
        *self.imp().image_source.borrow_mut() = Some(Box::new(f));
    }
}

/// Images in the room reserved below each visible image line.
fn draw_images(view: &NoteView, s: &gtk::Snapshot) {
    let source = view.imp().image_source.borrow();
    let Some(source) = source.as_ref() else { return };
    let Some(tag) = view.buffer().tag_table().lookup("img-line") else {
        return;
    };
    let vis = view.visible_rect();
    let bottom = vis.y() + vis.height();
    let (mut line, _) = view.line_at_y(vis.y());
    loop {
        let (y, h) = view.line_yrange(&line);
        if y > bottom {
            break;
        }
        if line.has_tag(&tag)
            && let Some((tex, w, ih)) = source(&line)
        {
            let x = view.iter_location(&line).x() as f32;
            let top = (y + h - crate::images::PAD) as f32 - ih;
            let r = rect(x, top, w, ih);
            s.push_rounded_clip(&gsk::RoundedRect::from_rect(r, 6.0));
            s.append_texture(&tex, &r);
            s.pop();
        }
        if !line.forward_line() {
            break;
        }
    }
}

/// Find-bar highlights behind the text. Only matches on visible lines are
/// drawn; those in hidden frontmatter or drawn tables are skipped.
fn draw_matches(view: &NoteView, s: &gtk::Snapshot) {
    let matches = view.imp().matches.borrow();
    if matches.is_empty() {
        return;
    }
    let current = view.imp().current_match.get();
    let buffer = view.buffer();
    let table = buffer.tag_table();
    let skip: Vec<gtk::TextTag> = ["fm-hide", "table-hide"]
        .iter()
        .filter_map(|n| table.lookup(n))
        .collect();
    let vis = view.visible_rect();
    let (top, _) = view.line_at_y(vis.y());
    let (mut bottom, _) = view.line_at_y(vis.y() + vis.height());
    bottom.forward_to_line_end();
    let (first, last) = (top.offset(), bottom.offset());
    let from = matches.partition_point(|m| m.1 < first);
    let left = TextViewExt::left_margin(view) as f32;
    let right = (vis.x() + vis.width() - TextViewExt::right_margin(view)) as f32;
    for (i, &(a, b)) in matches.iter().enumerate().skip(from) {
        if a > last {
            break;
        }
        let start = buffer.iter_at_offset(a);
        if skip.iter().any(|t| start.has_tag(t)) {
            continue;
        }
        let end = buffer.iter_at_offset(b);
        let color = if i as i32 == current {
            gdk::RGBA::new(0.96, 0.76, 0.07, 0.75)
        } else {
            gdk::RGBA::new(0.96, 0.83, 0.18, 0.3)
        };
        let r0 = view.iter_location(&start);
        // Position of the end (its last char's right edge, on its own line).
        let mut before_end = end;
        before_end.backward_char();
        let r1 = view.iter_location(&before_end);
        let (x0, y0, h0) = (r0.x() as f32, r0.y() as f32, r0.height() as f32);
        let (x1, y1, h1) = ((r1.x() + r1.width()) as f32, r1.y() as f32, r1.height() as f32);
        if y0 == y1 {
            fill_rounded(s, rect(x0, y0, (x1 - x0).max(2.0), h0), 3.0, &color);
        } else {
            // Wrapped over display lines: start to the right edge, then the
            // left edge to the end (lines in between are rare and skipped).
            fill_rounded(s, rect(x0, y0, (right - x0).max(2.0), h0), 3.0, &color);
            fill_rounded(s, rect(left, y1, (x1 - left).max(2.0), h1), 3.0, &color);
        }
    }
}

struct Colors {
    muted: gdk::RGBA,
    accent: gdk::RGBA,
    on_accent: gdk::RGBA,
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> graphene::Rect {
    graphene::Rect::new(x, y, w, h)
}

fn fill_rounded(s: &gtk::Snapshot, r: graphene::Rect, radius: f32, color: &gdk::RGBA) {
    s.push_rounded_clip(&gsk::RoundedRect::from_rect(r, radius));
    s.append_color(color, &r);
    s.pop();
}

/// Snapshot coordinates here are buffer coordinates.
fn draw_decorations(view: &gtk::TextView, s: &gtk::Snapshot) {
    let buffer = view.buffer();
    let table = buffer.tag_table();
    let (Some(task), Some(bullet), Some(rule), Some(quote), Some(hidden), Some(syntax), Some(link), Some(reveal)) = (
        table.lookup("task"),
        table.lookup("bullet"),
        table.lookup("rule"),
        table.lookup("quote"),
        table.lookup("hidden"),
        table.lookup("syntax"),
        table.lookup("link"),
        table.lookup("reveal"),
    ) else {
        return;
    };
    let dark = adw::StyleManager::default().is_dark();
    let c = Colors {
        muted: syntax
            .foreground_rgba()
            .unwrap_or(gdk::RGBA::new(0.5, 0.5, 0.5, 1.0)),
        accent: link
            .foreground_rgba()
            .unwrap_or(gdk::RGBA::new(0.23, 0.44, 0.85, 1.0)),
        on_accent: if dark {
            gdk::RGBA::new(0.1, 0.1, 0.12, 1.0)
        } else {
            gdk::RGBA::WHITE
        },
    };

    let hover = view
        .downcast_ref::<NoteView>()
        .map_or(-1, |v| v.imp().hover_task.get());
    let vis = view.visible_rect();
    let bottom = vis.y() + vis.height();
    let right = (vis.x() + vis.width() - TextViewExt::right_margin(view)) as f32;
    let table_hide = table.lookup("table-hide");
    let table_colors = crate::table_render::Colors {
        fg: view.color(),
    };
    let avail = (view.width() - TextViewExt::left_margin(view) - TextViewExt::right_margin(view))
        .max(100) as f32;
    // The table being drawn: (first line, line count, layout).
    let mut current: Option<(i32, usize, std::rc::Rc<crate::table_render::TableLayout>)> = None;
    let (mut line, _) = view.line_at_y(vis.y());
    loop {
        let (y, h) = view.line_yrange(&line);
        if y > bottom {
            break;
        }
        let left = view.iter_location(&line).x() as f32;

        if let Some(hide) = &table_hide
            && line.has_tag(hide)
        {
            let l = line.line();
            if current
                .as_ref()
                .is_none_or(|(first, n, _)| l < *first || l >= first + *n as i32)
            {
                let (first, lines) = crate::table_render::table_lines(view, hide, &line);
                let t = crate::table_render::layout(view, &lines, avail, &c.accent);
                current = Some((first, lines.len(), t));
            }
            if let Some((first, n, t)) = &current {
                let idx = (l - first) as usize;
                let (ty, th) = crate::table_render::row_extent(view, &line);
                let (ty, th) = (ty as f32, th as f32);
                crate::table_render::draw_row(s, t, idx, idx + 1 == *n, left, ty, th, &table_colors);
                if let Some(nv) = view.downcast_ref::<NoteView>() {
                    draw_table_handles(nv, s, *first, idx, t, left, ty, th, &c);
                }
            }
        }

        if line.has_tag(&quote) {
            fill_rounded(s, rect(left - 14.0, y as f32, 3.0, h as f32), 1.5, &c.muted);
        }
        if line.has_tag(&rule) && line.has_tag(&hidden) {
            let mid = y as f32 + h as f32 / 2.0;
            let mut col = c.muted;
            col.set_alpha(0.5);
            s.append_color(&col, &rect(left, mid, right - left, 1.0));
        }

        // Tasks and bullets inside this line.
        let mut end = line;
        if !end.ends_line() {
            end.forward_to_line_end();
        }
        for tag in [&task, &bullet] {
            let mut it = line;
            loop {
                if !it.has_tag(tag) && !it.forward_to_tag_toggle(Some(tag)) {
                    break;
                }
                if it.offset() >= end.offset() {
                    break;
                }
                let start = it;
                it.forward_to_tag_toggle(Some(tag));
                if start.has_tag(&reveal) {
                    // Cursor line: the raw marker text shows instead.
                    if it.offset() >= end.offset() {
                        break;
                    }
                    continue;
                }
                // The marker glyphs are shrunk to nothing; take the box's
                // extent from where they start to where the next (normal
                // size) character begins, and its height from that char.
                let loc = view.iter_location(&start);
                let next = view.iter_location(&it);
                let x = loc.x() as f32;
                let width = (next.x() - loc.x()).max(8) as f32;
                let (y, h) = (next.y() as f32, next.height() as f32);
                if tag == &task {
                    let checked = buffer.text(&start, &it, true).contains(['x', 'X']);
                    let hovered = start.offset() == hover;
                    draw_checkbox(s, x, y, width, h, checked, hovered, &c);
                } else {
                    let r = 2.6_f32;
                    let cx = x + width / 2.0;
                    let cy = y + h * 0.55;
                    fill_rounded(s, rect(cx - r, cy - r, 2.0 * r, 2.0 * r), r, &c.muted);
                }
                if it.offset() >= end.offset() {
                    break;
                }
            }
        }

        if !line.forward_line() {
            break;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_checkbox(
    s: &gtk::Snapshot,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    checked: bool,
    hovered: bool,
    c: &Colors,
) {
    let size = (h * 0.62).min(w).round();
    let bx = (x + (w - size) / 2.0).round();
    let by = (y + (h - size) / 2.0 + h * 0.04).round();
    let r = rect(bx, by, size, size);
    let rr = gsk::RoundedRect::from_rect(r, 3.5);
    if checked {
        fill_rounded(s, r, 3.5, &c.accent);
        if hovered {
            let mut glow = gdk::RGBA::WHITE;
            glow.set_alpha(0.18);
            fill_rounded(s, r, 3.5, &glow);
        }
        let pb = gsk::PathBuilder::new();
        pb.move_to(bx + size * 0.24, by + size * 0.52);
        pb.line_to(bx + size * 0.43, by + size * 0.71);
        pb.line_to(bx + size * 0.77, by + size * 0.31);
        let stroke = gsk::Stroke::new(size * 0.13);
        stroke.set_line_cap(gsk::LineCap::Round);
        stroke.set_line_join(gsk::LineJoin::Round);
        s.append_stroke(&pb.to_path(), &stroke, &c.on_accent);
    } else {
        let mut border = if hovered { c.accent } else { c.muted };
        border.set_alpha(0.9);
        if hovered {
            let mut fill = c.accent;
            fill.set_alpha(0.15);
            fill_rounded(s, r, 3.5, &fill);
        }
        s.append_border(&rr, &[1.5; 4], &[border; 4]);
    }
}
