//! The "Properties" panel shown in place of a note's frontmatter when the
//! cursor is outside it (Obsidian-style). It is display-only: every action
//! goes back to the editor as an edit of the raw YAML lines, so the file
//! stays exactly what the user wrote.

use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, glib};
use jotdown_core::frontmatter::{Frontmatter, Kind, Property, Value};

pub enum Action {
    /// Put the cursor at the end of this line (shows the raw YAML).
    Edit(usize),
    /// Delete this line (a block-list item).
    RemoveLine(usize),
    /// Rewrite `key: true/false` on this line.
    SetBool(usize, bool),
    /// Add an empty line before the closing `---` and put the cursor there.
    Add,
}

pub type Handler = Rc<dyn Fn(Action)>;

fn icon_for(kind: Kind) -> &'static str {
    match kind {
        Kind::Tags => "user-bookmarks-symbolic",
        Kind::List => "view-list-bullet-symbolic",
        Kind::Date => "x-office-calendar-symbolic",
        Kind::DateTime => "preferences-system-time-symbolic",
        Kind::Number => "accessories-calculator-symbolic",
        Kind::Bool => "checkbox-checked-symbolic",
        Kind::Link => "insert-link-symbolic",
        Kind::Text | Kind::Empty => "format-justify-left-symbolic",
    }
}

fn label(text: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    for c in classes {
        l.add_css_class(c);
    }
    l
}

fn format_date(s: &str) -> Option<String> {
    let y = s.get(0..4)?.parse().ok()?;
    let m = s.get(5..7)?.parse().ok()?;
    let d = s.get(8..10)?.parse().ok()?;
    let dt = glib::DateTime::from_local(y, m, d, 0, 0, 0.0).ok()?;
    let date = dt.format("%-d %b %Y").ok()?.to_string();
    match s.get(11..16) {
        Some(t) if s.len() >= 16 => Some(format!("{date}, {t}")),
        _ => Some(date),
    }
}

fn on_click(w: &impl IsA<gtk::Widget>, f: impl Fn() + 'static) {
    // Clicks on a control inside the row (checkbox, remove button) belong
    // to that control.
    fn on_control(g: &gtk::GestureClick, x: f64, y: f64) -> bool {
        let Some(row) = g.widget() else { return false };
        let mut w = row.pick(x, y, gtk::PickFlags::DEFAULT);
        while let Some(cur) = w {
            if cur == row {
                break;
            }
            if cur.is::<gtk::Button>() || cur.is::<gtk::CheckButton>() {
                return true;
            }
            w = cur.parent();
        }
        false
    }
    let g = gtk::GestureClick::new();
    g.set_button(gdk::BUTTON_PRIMARY);
    g.connect_released(move |g, _, x, y| {
        if on_control(g, x, y) {
            return;
        }
        g.set_state(gtk::EventSequenceState::Claimed);
        f();
    });
    // Claim on press too, so the text view underneath doesn't start a
    // selection.
    g.connect_pressed(|g, _, x, y| {
        if !on_control(g, x, y) {
            g.set_state(gtk::EventSequenceState::Claimed);
        }
    });
    w.add_controller(g);
}

fn value_widget(p: &Property, on: &Handler) -> gtk::Widget {
    let kind = p.kind();
    match &p.value {
        Value::Empty => label("Empty", &["dim-label"]).upcast(),
        Value::List { items, own_lines } => {
            let b = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            for item in items {
                let pill = gtk::Box::new(gtk::Orientation::Horizontal, 2);
                pill.add_css_class(if kind == Kind::Tags { "prop-pill" } else { "prop-item" });
                pill.append(&label(&item.text, &[]));
                if *own_lines {
                    let x = gtk::Button::builder()
                        .icon_name("window-close-symbolic")
                        .focus_on_click(false)
                        .focusable(false)
                        .tooltip_text(format!("Remove {}", item.text))
                        .css_classes(["flat", "circular", "prop-remove"])
                        .cursor(&gdk::Cursor::from_name("pointer", None).expect("cursor"))
                        .build();
                    x.update_property(&[gtk::accessible::Property::Label(&format!("Remove {}", item.text))]);
                    let (on, line) = (on.clone(), item.line);
                    x.connect_clicked(move |_| on(Action::RemoveLine(line)));
                    pill.append(&x);
                }
                b.append(&pill);
            }
            b.upcast()
        }
        Value::Text(t) => match kind {
            Kind::Date | Kind::DateTime => {
                let b = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                b.append(&gtk::Image::from_icon_name("x-office-calendar-symbolic"));
                b.append(&label(&format_date(t).unwrap_or_else(|| t.clone()), &[]));
                b.upcast()
            }
            Kind::Bool => {
                let c = gtk::CheckButton::builder()
                    .active(t == "true")
                    .focus_on_click(false)
                    .focusable(false)
                    .cursor(&gdk::Cursor::from_name("pointer", None).expect("cursor"))
                    .build();
                let (on, line) = (on.clone(), p.line);
                c.connect_toggled(move |c| on(Action::SetBool(line, c.is_active())));
                c.upcast()
            }
            Kind::Link if t.starts_with("http") => {
                let l = label("", &[]);
                l.set_markup(&format!(
                    "<a href=\"{0}\">{0}</a>",
                    glib::markup_escape_text(t)
                ));
                l.upcast()
            }
            _ => label(t, &[]).upcast(),
        },
    }
}

/// Build the panel's contents for `fm`.
pub fn build(fm: &Frontmatter, on: &Handler) -> gtk::Widget {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 2);
    root.add_css_class("properties");
    root.append(&label("Properties", &["properties-title"]));

    let keys = gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal);
    for p in &fm.props {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        row.add_css_class("prop-row");
        row.set_cursor_from_name(Some("text"));

        let key = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        key.append(&gtk::Image::from_icon_name(icon_for(p.kind())));
        let name = label(&p.key, &["prop-key"]);
        name.set_width_chars(10);
        name.set_max_width_chars(18);
        key.append(&name);
        keys.add_widget(&key);
        row.append(&key);

        let value = value_widget(p, on);
        value.set_hexpand(true);
        value.set_margin_start(16);
        row.append(&value);

        let (on, line) = (on.clone(), p.last_line);
        on_click(&row, move || on(Action::Edit(line)));
        root.append(&row);
    }

    let add = gtk::Button::builder()
        .focus_on_click(false)
        .focusable(false)
        .halign(gtk::Align::Start)
        .css_classes(["flat", "prop-add"])
        .build();
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    content.append(&gtk::Image::from_icon_name("list-add-symbolic"));
    content.append(&gtk::Label::new(Some("Add property")));
    add.set_child(Some(&content));
    let on = on.clone();
    add.connect_clicked(move |_| on(Action::Add));
    root.append(&add);
    root.upcast()
}

#[cfg(test)]
mod tests {
    #[test]
    fn dates() {
        assert_eq!(super::format_date("2018-02-01").as_deref(), Some("1 Feb 2018"));
        assert_eq!(
            super::format_date("2018-02-01T09:30").as_deref(),
            Some("1 Feb 2018, 09:30")
        );
    }
}
