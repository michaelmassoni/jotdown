//! Obsidian Bases (`.base` files): a bar of the file's views
//! and the chosen one drawn as a table, cards or a list. Clicking a note
//! opens it. Notes are read on a worker thread (`core::bases::load_rows`)
//! and re-read when the vault changes (`refresh`).

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, glib};
use jotdown_core::bases::{self, Base, Kind, Output, Row, TableView};
use jotdown_core::links::{self, Link};

type OpenHandler = RefCell<Option<Box<dyn Fn(&Path)>>>;

pub struct BaseView {
    pub widget: gtk::Box,
    views: gtk::Box,
    count: gtk::Label,
    /// "Columns" popover, for table views made in Jotdown.
    edit: gtk::MenuButton,
    table_view: RefCell<Option<TableView>>,
    scroller: gtk::ScrolledWindow,
    path: RefCell<Option<PathBuf>>,
    vault: RefCell<Option<PathBuf>>,
    base: RefCell<Option<Base>>,
    rows: RefCell<Rc<Vec<Row>>>,
    current: Cell<usize>,
    /// Bumped per load, so an older load finishing late is ignored.
    generation: Cell<u64>,
    refresh_pending: Cell<bool>,
    on_open: OpenHandler,
    this: RefCell<std::rc::Weak<BaseView>>,
}

impl BaseView {
    pub fn new() -> Rc<Self> {
        let views = gtk::Box::builder().css_classes(["linked"]).build();
        let count = gtk::Label::builder().css_classes(["dim-label"]).hexpand(true).xalign(1.0).build();
        let edit = gtk::MenuButton::builder()
            .label("Columns")
            .tooltip_text("Choose the tag and columns")
            .visible(false)
            .build();
        let popover = gtk::Popover::new();
        edit.set_popover(Some(&popover));
        let bar = gtk::Box::builder()
            .spacing(12)
            .margin_start(18)
            .margin_end(18)
            .margin_top(12)
            .margin_bottom(6)
            .build();
        bar.append(&views);
        bar.append(&count);
        bar.append(&edit);
        let scroller = gtk::ScrolledWindow::builder().vexpand(true).build();
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.append(&bar);
        widget.append(&scroller);
        let v = Rc::new(BaseView {
            widget,
            views,
            count,
            edit,
            table_view: RefCell::new(None),
            scroller,
            path: RefCell::new(None),
            vault: RefCell::new(None),
            base: RefCell::new(None),
            rows: RefCell::new(Rc::new(Vec::new())),
            current: Cell::new(0),
            generation: Cell::new(0),
            refresh_pending: Cell::new(false),
            on_open: RefCell::new(None),
            this: RefCell::new(std::rc::Weak::new()),
        });
        *v.this.borrow_mut() = Rc::downgrade(&v);
        let w = Rc::downgrade(&v);
        popover.connect_show(move |_| {
            if let Some(v) = w.upgrade() {
                v.fill_editor();
            }
        });
        v
    }

    /// Called with a note's path when it is clicked.
    pub fn connect_open(&self, f: impl Fn(&Path) + 'static) {
        *self.on_open.borrow_mut() = Some(Box::new(f));
    }

    pub fn path(&self) -> Option<PathBuf> {
        self.path.borrow().clone()
    }

    /// Show the `.base` file `path` of `vault`.
    pub fn open(&self, path: &Path, vault: &Path) -> std::io::Result<()> {
        let text = std::fs::read_to_string(path)?;
        let base = bases::parse(&text);
        let same = self.path.borrow().as_deref() == Some(path);
        *self.path.borrow_mut() = Some(path.to_path_buf());
        *self.vault.borrow_mut() = Some(vault.to_path_buf());
        if !same {
            self.current.set(0);
        }
        self.current.set(self.current.get().min(base.views.len().saturating_sub(1)));
        *self.base.borrow_mut() = Some(base);
        let tv = TableView::read(&text);
        self.edit.set_visible(tv.is_some());
        *self.table_view.borrow_mut() = tv;
        self.build_switcher();
        self.render();
        self.reload_rows();
        Ok(())
    }

    /// Store an edited table view and show it (the notes stay loaded).
    fn save(&self, tv: TableView) {
        let Some(path) = self.path() else { return };
        let text = tv.write();
        if let Err(e) = jotdown_core::vault::write_atomic(&path, &text) {
            self.count.set_label(&format!("Could not save: {}", jotdown_core::vault::describe_io_error(&e)));
            return;
        }
        *self.base.borrow_mut() = Some(bases::parse(&text));
        *self.table_view.borrow_mut() = Some(tv);
        self.render();
        if self.edit.popover().is_some_and(|p| p.is_visible()) {
            // Rebuilt after the click that changed it has finished.
            let w = self.this.borrow().clone();
            glib::idle_add_local_once(move || {
                if let Some(v) = w.upgrade() {
                    v.fill_editor();
                }
            });
        }
    }

    /// Change the table view with `f` and save it.
    fn edit_view(&self, f: impl FnOnce(&mut TableView)) {
        let Some(mut tv) = self.table_view.borrow().clone() else { return };
        f(&mut tv);
        self.save(tv);
    }

    /// The "Columns" popover: the tag, then every field of its notes with
    /// a check to show it and arrows to move it.
    fn fill_editor(&self) {
        let Some(pop) = self.edit.popover() else { return };
        let Some(tv) = self.table_view.borrow().clone() else { return };
        let rows = self.rows.borrow().clone();
        let w = self.this.borrow().clone();
        let page = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .margin_start(6)
            .margin_end(6)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        // Tag.
        let mut tags = bases::tag_counts(&rows);
        if !tags.iter().any(|(t, _)| *t == tv.tag) {
            tags.insert(0, (tv.tag.clone(), 0));
        }
        let labels: Vec<String> = tags.iter().map(|(t, n)| format!("#{t} ({n})")).collect();
        let tag = gtk::DropDown::from_strings(&labels.iter().map(String::as_str).collect::<Vec<_>>());
        tag.set_enable_search(true);
        tag.set_expression(Some(gtk::PropertyExpression::new(gtk::StringObject::static_type(), None::<gtk::Expression>, "string")));
        tag.set_selected(tags.iter().position(|(t, _)| *t == tv.tag).unwrap_or(0) as u32);
        let r = rows.clone();
        let ww = w.clone();
        tag.connect_selected_notify(move |d| {
            let (Some(v), Some((t, _))) = (ww.upgrade(), tags.get(d.selected() as usize)) else { return };
            if v.table_view.borrow().as_ref().is_some_and(|tv| tv.tag != *t) {
                // A new tag has other fields: start its columns afresh.
                let sort = v.table_view.borrow().as_ref().and_then(|tv| tv.sort.clone()).filter(|(p, _)| p == "file.name");
                let mut tv = TableView::new(t, &r);
                tv.sort = sort;
                v.save(tv);
            }
        });
        let tag_row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        tag_row.append(&gtk::Label::builder().label("Notes tagged").hexpand(true).xalign(0.0).build());
        tag_row.append(&tag);
        page.append(&tag_row);
        page.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        // Columns: shown ones in order, then the rest.
        let base = self.base.borrow();
        let label = |p: &str| base.as_ref().map_or_else(|| bases::humanise(p), |b| b.label(p));
        let mut fields: Vec<String> = tv.columns.iter().skip(1).cloned().collect();
        let shown = fields.len();
        for f in bases::fields_for_tag(&rows, &tv.tag) {
            if !fields.contains(&f) {
                fields.push(f);
            }
        }
        let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
        for (i, prop) in fields.iter().enumerate() {
            let on = i < shown;
            let text = if on { label(prop) } else { bases::humanise(prop.strip_prefix("note.").unwrap_or(prop)) };
            let check = gtk::CheckButton::builder().label(&text).active(on).hexpand(true).build();
            let (ww, p) = (w.clone(), prop.clone());
            check.connect_toggled(move |c| {
                if let Some(v) = ww.upgrade() {
                    let on = c.is_active();
                    v.edit_view(|tv| if on { tv.add_column(&p) } else { tv.remove_column(&p) });
                }
            });
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            line.append(&check);
            for (icon, by, tip) in [("go-up-symbolic", -1, "Move Up"), ("go-down-symbolic", 1, "Move Down")] {
                let b = gtk::Button::builder().icon_name(icon).tooltip_text(tip).css_classes(["flat", "circular"]).build();
                b.set_sensitive(on && (by < 0 && i > 0 || by > 0 && i + 1 < shown));
                b.set_opacity(if on { 1.0 } else { 0.0 });
                let ww = w.clone();
                b.connect_clicked(move |_| {
                    if let Some(v) = ww.upgrade() {
                        v.edit_view(|tv| tv.move_column(i + 1, by));
                    }
                });
                line.append(&b);
            }
            list.append(&line);
        }
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(420)
            .child(&list)
            .build();
        page.append(&scroll);
        pop.set_child(Some(&page));
    }

    pub fn close(&self) {
        self.path.borrow_mut().take();
        self.base.borrow_mut().take();
        self.generation.set(self.generation.get() + 1);
    }

    /// Notes changed on disk: re-read them (and the base file itself).
    pub fn refresh(&self) {
        let (Some(p), Some(v)) = (self.path(), self.vault.borrow().clone()) else { return };
        let _ = self.open(&p, &v);
    }

    /// `refresh` shortly, once a burst of changes (a sync) settles.
    pub fn refresh_later(&self) {
        if self.refresh_pending.replace(true) {
            return;
        }
        let w = self.this.borrow().clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(700), move || {
            if let Some(v) = w.upgrade() {
                v.refresh_pending.set(false);
                v.refresh();
            }
        });
    }

    fn reload_rows(&self) {
        let Some(vault) = self.vault.borrow().clone() else { return };
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(bases::load_rows(&vault));
        });
        let w = self.this.borrow().clone();
        glib::spawn_future_local(async move {
            let (Ok(rows), Some(v)) = (rx.recv().await, w.upgrade()) else { return };
            if v.generation.get() != generation {
                return;
            }
            *v.rows.borrow_mut() = Rc::new(rows);
            v.render();
        });
    }

    fn build_switcher(&self) {
        while let Some(c) = self.views.first_child() {
            self.views.remove(&c);
        }
        let base = self.base.borrow();
        let Some(base) = base.as_ref() else { return };
        let mut group: Option<gtk::ToggleButton> = None;
        for (i, view) in base.views.iter().enumerate() {
            let icon = match view.kind {
                Kind::Table => "view-grid-symbolic",
                Kind::Cards => "view-app-grid-symbolic",
                Kind::List => "view-list-symbolic",
            };
            let content = adw::ButtonContent::builder().icon_name(icon).label(&view.name).build();
            let b = gtk::ToggleButton::builder().child(&content).active(i == self.current.get()).build();
            if let Some(g) = &group {
                b.set_group(Some(g));
            } else {
                group = Some(b.clone());
            }
            let w = self.this.borrow().clone();
            b.connect_toggled(move |b| {
                if let (true, Some(v)) = (b.is_active(), w.upgrade()) {
                    v.current.set(i);
                    v.render();
                }
            });
            self.views.append(&b);
        }
        self.views.set_visible(base.views.len() > 1);
    }

    fn render(&self) {
        let base = self.base.borrow();
        let Some(base) = base.as_ref() else { return };
        let rows = self.rows.borrow().clone();
        let out = base.evaluate(self.current.get(), &rows);
        let n = out.count;
        self.count.set_label(&if n == 1 { "1 note".into() } else { format!("{n} notes") });
        let kind = base.views.get(self.current.get()).map_or(Kind::Table, |v| v.kind);
        let body: gtk::Widget = match kind {
            Kind::Table => self.table(&out).upcast(),
            Kind::Cards => self.cards(&out).upcast(),
            Kind::List => self.list(&out).upcast(),
        };
        let page = gtk::Box::new(gtk::Orientation::Vertical, 12);
        page.set_margin_start(18);
        page.set_margin_end(18);
        page.set_margin_bottom(18);
        if !base.warnings.is_empty() {
            let w = gtk::Label::builder()
                .label(base.warnings.join("\n"))
                .wrap(true)
                .xalign(0.0)
                .css_classes(["dim-label", "caption"])
                .build();
            page.append(&w);
        }
        page.append(&body);
        self.scroller.set_child(Some(&page));
    }

    /// A note's name as a link-style button that opens it.
    fn note_button(&self, path: &Path, text: &str) -> gtk::Button {
        let label = gtk::Label::builder()
            .label(if text.is_empty() { "(untitled)" } else { text })
            .xalign(0.0)
            // Short names are never cut (the width estimate runs narrow).
            .ellipsize(if text.chars().count() > 24 { gtk::pango::EllipsizeMode::End } else { gtk::pango::EllipsizeMode::None })
            .max_width_chars(40)
            .width_chars(text.chars().count().clamp(6, 24) as i32)
            .build();
        let b = gtk::Button::builder().child(&label).css_classes(["flat", "base-link"]).build();
        b.set_cursor_from_name(Some("pointer"));
        let w = self.this.borrow().clone();
        let p = path.to_path_buf();
        b.connect_clicked(move |_| {
            if let Some(v) = w.upgrade()
                && let Some(f) = &*v.on_open.borrow()
            {
                f(&p);
            }
        });
        b
    }

    fn table(&self, out: &Output) -> gtk::Grid {
        let grid = gtk::Grid::builder().column_spacing(0).row_spacing(0).halign(gtk::Align::Start).css_classes(["base-table"]).build();
        let sort = self.table_view.borrow().as_ref().map(|tv| tv.sort.clone());
        for (c, label) in out.labels.iter().enumerate() {
            let h = gtk::Label::builder().label(label).xalign(0.0).css_classes(["heading", "dim-label"]).build();
            let Some(sort) = &sort else {
                h.add_css_class("base-cell");
                h.add_css_class("base-head");
                grid.attach(&h, c as i32, 0, 1, 1);
                continue;
            };
            // Table views: click a heading to sort by it, again to reverse.
            let prop = out.columns[c].clone();
            let inner = gtk::Box::new(gtk::Orientation::Horizontal, 4);
            inner.append(&h);
            if let Some((p, asc)) = sort
                && *p == prop
            {
                inner.append(&gtk::Image::from_icon_name(if *asc { "pan-up-symbolic" } else { "pan-down-symbolic" }));
            }
            let b = gtk::Button::builder()
                .child(&inner)
                .css_classes(["flat", "base-heading", "base-cell", "base-head"])
                .tooltip_text("Sort by this column")
                .build();
            let w = self.this.borrow().clone();
            b.connect_clicked(move |_| {
                if let Some(v) = w.upgrade() {
                    v.edit_view(|tv| tv.sort_by(&prop));
                }
            });
            grid.attach(&b, c as i32, 0, 1, 1);
        }
        let mut r = 1;
        let cell = |text: &str| {
            gtk::Label::builder()
                .label(text)
                .xalign(0.0)
                .ellipsize(if text.chars().count() > 24 { gtk::pango::EllipsizeMode::End } else { gtk::pango::EllipsizeMode::None })
                .max_width_chars(40)
                // Short values are never cut; long ones get 24 chars.
                .width_chars(text.chars().count().min(24) as i32)
                .selectable(true)
                .tooltip_text(text)
                .css_classes(["base-cell"])
                .build()
        };
        for g in &out.groups {
            if let Some(label) = &g.label {
                let h = gtk::Label::builder()
                    .label(if label.is_empty() { "(none)" } else { label.as_str() })
                    .xalign(0.0)
                    .css_classes(["title-4", "base-cell", "base-group"])
                    .build();
                grid.attach(&h, 0, r, out.labels.len().max(1) as i32, 1);
                r += 1;
            }
            for row in &g.rows {
                for (c, text) in row.cells.iter().enumerate() {
                    let w: gtk::Widget = if c == 0 {
                        let b = self.note_button(&row.path, text);
                        b.add_css_class("base-cell");
                        b.upcast()
                    } else {
                        cell(text).upcast()
                    };
                    grid.attach(&w, c as i32, r, 1, 1);
                }
                r += 1;
            }
        }
        if out.summaries.iter().any(Option::is_some) {
            for (c, s) in out.summaries.iter().enumerate() {
                let l = gtk::Label::builder()
                    .label(s.as_deref().unwrap_or(""))
                    .xalign(0.0)
                    .css_classes(["dim-label", "base-cell", "base-head"])
                    .build();
                grid.attach(&l, c as i32, r, 1, 1);
            }
        }
        grid
    }

    fn cards(&self, out: &Output) -> gtk::Box {
        let page = gtk::Box::new(gtk::Orientation::Vertical, 12);
        let vault = self.vault.borrow().clone();
        for g in &out.groups {
            if let Some(label) = &g.label {
                page.append(&gtk::Label::builder().label(label).xalign(0.0).css_classes(["title-4"]).build());
            }
            let flow = gtk::FlowBox::builder()
                .halign(gtk::Align::Start)
                .selection_mode(gtk::SelectionMode::None)
                .homogeneous(true)
                .min_children_per_line(1)
                .max_children_per_line(6)
                .column_spacing(12)
                .row_spacing(12)
                .build();
            for row in &g.rows {
                let card = gtk::Box::builder()
                    .orientation(gtk::Orientation::Vertical)
                    .spacing(4)
                    .css_classes(["card", "base-card"])
                    .width_request(220)
                    .build();
                let image = row
                    .image
                    .as_deref()
                    .zip(vault.as_deref())
                    .and_then(|(img, v)| local_image(img, &row.path, v));
                let pic = match image {
                    Some(p) => {
                        let pic = gtk::Picture::for_filename(p);
                        pic.set_content_fit(gtk::ContentFit::Cover);
                        pic.set_height_request(120);
                        pic.upcast::<gtk::Widget>()
                    }
                    None => {
                        let ph = gtk::Image::from_icon_name("image-x-generic-symbolic");
                        ph.set_pixel_size(32);
                        ph.set_height_request(120);
                        ph.add_css_class("dim-label");
                        ph.upcast()
                    }
                };
                pic.add_css_class("base-card-image");
                card.append(&pic);
                let title = row.cells.first().cloned().unwrap_or_default();
                let title_btn = self.note_button(&row.path, &title);
                if let Some(l) = title_btn.child().and_downcast::<gtk::Label>() {
                    l.set_max_width_chars(24);
                    l.set_width_chars(24);
                }
                card.append(&title_btn);
                for (c, text) in row.cells.iter().enumerate().skip(1) {
                    if text.is_empty() {
                        continue;
                    }
                    let l = gtk::Label::builder()
                        .label(format!("{}: {text}", out.labels.get(c).map_or("", |s| s.as_str())))
                        .max_width_chars(28)
                        .tooltip_text(text)
                        .xalign(0.0)
                        .ellipsize(gtk::pango::EllipsizeMode::End)
                        .margin_start(12)
                        .margin_end(12)
                        .css_classes(["caption"])
                        .build();
                    card.append(&l);
                }
                card.append(&gtk::Box::builder().height_request(8).build());
                flow.append(&card);
            }
            page.append(&flow);
        }
        page
    }

    fn list(&self, out: &Output) -> gtk::Box {
        let page = gtk::Box::new(gtk::Orientation::Vertical, 12);
        for g in &out.groups {
            if let Some(label) = &g.label {
                page.append(&gtk::Label::builder().label(label).xalign(0.0).css_classes(["title-4"]).build());
            }
            let lb = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).build();
            for row in &g.rows {
                let rest: Vec<&str> = row.cells.iter().skip(1).map(String::as_str).filter(|s| !s.is_empty()).collect();
                let title = row.cells.first().cloned().unwrap_or_default();
                let r = adw::ActionRow::builder()
                    .title(glib::markup_escape_text(if title.is_empty() { "(untitled)" } else { &title }))
                    .subtitle(glib::markup_escape_text(&rest.join(" · ")))
                    .activatable(true)
                    .build();
                let w = self.this.borrow().clone();
                let p = row.path.clone();
                r.connect_activated(move |_| {
                    if let Some(v) = w.upgrade()
                        && let Some(f) = &*v.on_open.borrow()
                    {
                        f(&p);
                    }
                });
                lb.append(&r);
            }
            page.append(&lb);
        }
        page
    }
}

/// A card image stored in the vault (`[[img.png]]`, `img.png` or a vault
/// path); web images aren't fetched.
fn local_image(value: &str, note: &Path, vault: &Path) -> Option<PathBuf> {
    let v = value.trim();
    let link = if let Some(inner) = v.strip_prefix("[[").and_then(|s| s.strip_suffix("]]")) {
        Link::Wiki(inner.split('|').next().unwrap_or("").to_string())
    } else if links::is_external(v) {
        return None;
    } else {
        Link::Url(v.to_string())
    };
    links::resolve_image(&link, note, vault)
        .or_else(|| {
            // Vault-relative paths, as Obsidian writes them in properties.
            let p = vault.join(v);
            (p.starts_with(vault) && p.is_file()).then_some(p)
        })
        .filter(|p| gdk::Texture::from_filename(p).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;


    fn descendants(root: &gtk::Widget) -> Vec<gtk::Widget> {
        let mut out = Vec::new();
        let mut stack = vec![root.clone()];
        while let Some(w) = stack.pop() {
            let mut c = w.last_child();
            while let Some(x) = c {
                c = x.prev_sibling();
                stack.push(x);
            }
            out.push(w);
        }
        out
    }

    #[test]
    fn edits_table_views() {
        gtk::test_synced(|| {
            let _ = adw::init();
            let root = std::env::temp_dir().join(format!("jotdown-tv-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            std::fs::write(root.join("Rio.md"), "---\ntags: [vehicle]\nmake: Kia\nbody_type: Hatch\n---\n").unwrap();
            std::fs::write(root.join("Golf.md"), "---\ntags: [vehicle]\nmake: VW\n---\n").unwrap();
            let base = root.join("Vehicles.base");
            let rows = bases::load_rows(&root);
            std::fs::write(&base, TableView::new("vehicle", &rows).write()).unwrap();
            let v = BaseView::new();
            v.open(&base, &root).unwrap();
            let ctx = glib::MainContext::default();
            for _ in 0..200 {
                while ctx.iteration(false) {}
                if v.count.label() == "2 notes" {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(v.edit.is_visible());
            // Click "Make" twice: sorted by make, Z to A.
            let make = descendants(v.scroller.upcast_ref())
                .into_iter()
                .filter_map(|w| w.downcast::<gtk::Button>().ok())
                .find(|b| b.has_css_class("base-heading") && descendants(b.upcast_ref()).iter().any(|l| l.downcast_ref::<gtk::Label>().is_some_and(|l| l.label() == "Make")))
                .unwrap();
            make.emit_clicked();
            let make = descendants(v.scroller.upcast_ref())
                .into_iter()
                .filter_map(|w| w.downcast::<gtk::Button>().ok())
                .find(|b| b.has_css_class("base-heading") && descendants(b.upcast_ref()).iter().any(|l| l.downcast_ref::<gtk::Label>().is_some_and(|l| l.label() == "Make")))
                .unwrap();
            make.emit_clicked();
            let tv = TableView::read(&std::fs::read_to_string(&base).unwrap()).unwrap();
            assert_eq!(tv.sort, Some(("note.make".into(), false)));
            // Untick "Body Type" in the Columns popover.
            v.fill_editor();
            let pop = v.edit.popover().unwrap();
            let check = descendants(pop.upcast_ref())
                .into_iter()
                .filter_map(|w| w.downcast::<gtk::CheckButton>().ok())
                .find(|c| c.label().as_deref() == Some("Body Type"))
                .unwrap();
            check.set_active(false);
            let tv = TableView::read(&std::fs::read_to_string(&base).unwrap()).unwrap();
            assert_eq!(tv.columns, ["file.name", "note.make"]);
            let _ = std::fs::remove_dir_all(&root);
        });
    }
    #[test]
    fn shows_views_and_opens_notes() {
        gtk::test_synced(|| {
            let _ = adw::init();
            let root = std::env::temp_dir().join(format!("jotdown-base-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("Movies")).unwrap();
            std::fs::write(root.join("Movies/Heat.md"), "---\ntags: [movie]\nyear: 1995\n---\n").unwrap();
            std::fs::write(root.join("Movies/Up.md"), "---\ntags: [movie]\nyear: 2009\n---\n").unwrap();
            std::fs::write(root.join("Other.md"), "x").unwrap();
            std::fs::write(
                root.join("Movies.base"),
                "filters:\n  and:\n    - file.hasTag(\"movie\")\nviews:\n  - type: table\n    name: Table\n    order:\n      - file.name\n      - year\n    sort:\n      - property: year\n        direction: DESC\n  - type: list\n    name: List\n",
            )
            .unwrap();
            let v = BaseView::new();
            let opened = Rc::new(RefCell::new(None));
            let o = opened.clone();
            v.connect_open(move |p| *o.borrow_mut() = Some(p.to_path_buf()));
            v.open(&root.join("Movies.base"), &root).unwrap();
            let ctx = glib::MainContext::default();
            for _ in 0..200 {
                while ctx.iteration(false) {}
                if v.count.label() == "2 notes" {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert_eq!(v.count.label(), "2 notes");
            // Two views in the switcher; the table lists Up (2009) first.
            assert_eq!(v.views.observe_children().n_items(), 2);
            let mut stack = vec![v.scroller.clone().upcast::<gtk::Widget>()];
            let mut buttons = Vec::new();
            while let Some(w) = stack.pop() {
                if let Some(b) = w.downcast_ref::<gtk::Button>() {
                    buttons.push(b.clone());
                }
                let mut c = w.last_child();
                while let Some(x) = c {
                    c = x.prev_sibling();
                    stack.push(x);
                }
            }
            buttons.retain(|b| b.has_css_class("base-link"));
            assert_eq!(buttons.len(), 2);
            buttons[0].emit_clicked();
            assert_eq!(opened.borrow().as_deref(), Some(root.join("Movies/Up.md").as_path()));
            let _ = std::fs::remove_dir_all(&root);
        });
    }
}
