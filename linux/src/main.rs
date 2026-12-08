mod assist;
mod desktop;
mod editor;
mod find;
mod images;
mod note_view;
mod properties;
mod sidebar;
mod switcher;
mod table_render;
mod watch;
mod window;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use adw::prelude::*;
use gtk::{gdk, glib};

pub const APP_ID: &str = "io.github.michaelmassoni.Jotdown";

const CSS: &str = "
.note-view {
  font-size: 12.5pt;
}
.note-view text {
  background-color: @view_bg_color;
}
.navigation-sidebar .warning label { color: @warning_color; }

/* Cell editor over a drawn table cell */
.note-view entry.table-cell-editor,
.note-view entry.table-cell-editor:focus-within {
  min-height: 0;
  padding: 0 10px;
  border: 2px solid @accent_color;
  border-radius: 0;
  background-color: @view_bg_color;
  box-shadow: none;
  outline: none;
}

/* Properties panel (frontmatter) */
.properties {
  padding-bottom: 10px;
  border-bottom: 1px solid alpha(currentColor, 0.1);
}
.properties-title {
  font-weight: 700;
  font-size: 1.05em;
  margin-bottom: 6px;
}
.prop-row {
  min-height: 30px;
  padding: 0 6px;
  border-radius: 6px;
}
.prop-row:hover { background-color: alpha(currentColor, 0.05); }
.prop-row image { color: alpha(currentColor, 0.55); }
.prop-key { color: alpha(currentColor, 0.65); }
.prop-pill {
  background-color: alpha(@accent_bg_color, 0.22);
  color: @accent_color;
  border-radius: 99px;
  padding: 0 4px 0 10px;
  min-height: 24px;
}
.prop-item {
  background-color: alpha(currentColor, 0.08);
  border-radius: 6px;
  padding: 0 4px 0 8px;
  min-height: 24px;
}
.prop-remove {
  min-width: 18px;
  min-height: 18px;
  padding: 0;
  color: inherit;
}
.prop-remove image { color: inherit; -gtk-icon-size: 10px; }
.prop-add {
  margin-top: 2px;
  padding: 2px 6px;
  font-weight: normal;
  color: alpha(currentColor, 0.6);
}

/* / command menu and selection format bar */
.slash-menu > contents { padding: 4px; }
.slash-menu row { padding: 7px 10px; border-radius: 6px; }
.slash-hint { font-family: monospace; font-size: 0.85em; color: alpha(currentColor, 0.45); margin-left: 16px; }
.slash-glyph { color: alpha(currentColor, 0.6); }
.slash-glyph-text { font-weight: 700; font-size: 0.85em; }
.format-bar > contents { padding: 3px; }
.format-bar button { min-width: 30px; min-height: 30px; padding: 0 4px; }
.format-glyph { font-size: 1.05em; }
.format-bar separator { margin: 6px 3px; }

/* Zoom: menu row and on-screen indicator */
.zoom-row { padding: 2px 4px 6px; }
.zoom-level { font-weight: 600; font-feature-settings: 'tnum'; }
.zoom-osd { padding: 6px 14px; border-radius: 99px; font-weight: 600; font-feature-settings: 'tnum'; }
";

fn main() -> glib::ExitCode {
    let started = Instant::now();
    desktop::before_gtk_init();

    let app = adw::Application::builder()
        .application_id(APP_ID)
        // Debug runs (screenshots, timing) must not hand off to a running copy.
        .flags(
            if std::env::var_os("JOTDOWN_SCREENSHOT").is_some()
                || std::env::var_os("JOTDOWN_EXIT_ON_READY").is_some()
            {
                gtk::gio::ApplicationFlags::NON_UNIQUE
            } else {
                gtk::gio::ApplicationFlags::empty()
            },
        )
        .build();

    app.connect_startup(|app| {
        desktop::apply_settings();

        let provider = gtk::CssProvider::new();
        provider.load_from_string(CSS);
        gtk::style_context_add_provider_for_display(
            &gdk::Display::default().expect("display"),
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        app.set_accels_for_action("win.new-note", &["<Control>n"]);
        app.set_accels_for_action("win.open-vault", &["<Control>o"]);
        app.set_accels_for_action("win.toggle-sidebar", &["F9"]);
        app.set_accels_for_action("win.quick-open", &["<Control>p"]);
        app.set_accels_for_action("win.find", &["<Control>f"]);
        app.set_accels_for_action("win.find-replace", &["<Control>h"]);
        app.set_accels_for_action("win.go-back", &["<Alt>Left"]);
        app.set_accels_for_action("win.preferences", &["<Control>comma"]);
        app.set_accels_for_action("win.filter-notes", &["<Control><Shift>f"]);
        app.set_accels_for_action(
            "win.zoom-in",
            &["<Control>plus", "<Control>equal", "<Control>KP_Add"],
        );
        app.set_accels_for_action("win.zoom-out", &["<Control>minus", "<Control>KP_Subtract"]);
        app.set_accels_for_action("win.zoom-reset", &["<Control>0", "<Control>KP_0"]);
        app.set_accels_for_action("window.close", &["<Control>w"]);
    });

    let window: Rc<RefCell<Option<Rc<window::Window>>>> = Rc::default();
    app.connect_activate(move |app| {
        let mut slot = window.borrow_mut();
        let w = slot.get_or_insert_with(|| window::Window::new(app, started));
        w.win.present();
    });
    app.run()
}
