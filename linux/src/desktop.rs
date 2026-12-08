//! Fast startup without giving up the user's desktop settings.
//!
//! Measured on niri + Papirus icons: GTK's settings-portal path costs
//! ~600 ms at startup (984 ms vs 340 ms to first frame), mostly because it
//! makes GTK load the system icon theme, which is huge for Papirus. So,
//! outside Flatpak, we turn GTK's portal use off (`GDK_DEBUG=no-portals`)
//! and copy the settings that matter straight from GSettings (dconf), the
//! same source the portal reads, keeping them live. libadwaita still gets
//! dark mode / accent color via its own portal query.
//!
//! The icon theme stays Adwaita (bundled with libadwaita): the app only uses
//! a handful of symbolic icons. Set JOTDOWN_SYSTEM_ICONS=1 to use the system
//! icon theme and portals as usual.

use gtk::gio;
use gtk::prelude::*;

/// Call first thing in `main`, before GTK initializes.
pub fn before_gtk_init() {
    let flatpak = std::path::Path::new("/.flatpak-info").exists();
    if flatpak
        || std::env::var_os("JOTDOWN_SYSTEM_ICONS").is_some()
        || std::env::var_os("GDK_DEBUG").is_some()
    {
        return;
    }
    // Only if we can read the settings ourselves; otherwise keep the portal
    // (slower start, but the user's font and window buttons are respected).
    let have_schema = gio::SettingsSchemaSource::default()
        .and_then(|s| s.lookup("org.gnome.desktop.interface", true))
        .is_some();
    if !have_schema {
        return;
    }
    // SAFETY: called at the start of main, before any other thread exists.
    unsafe { std::env::set_var("GDK_DEBUG", "no-portals") };
    early_icon_theme();
}

/// GtkApplication's own startup looks up the app icon in the icon theme
/// before our `startup` handler runs, which loads the whole system theme
/// (~300 ms with Papirus). Initialise GTK and switch to Adwaita first.
fn early_icon_theme() {
    use gtk::glib::translate::IntoGlibPtr;
    if gtk::init().is_err() {
        return;
    }
    let Some(display) = gtk::gdk::Display::default() else {
        return;
    };
    // GTK keeps the display's icon theme as object data under this key and
    // creates it (loading the configured theme in a thread) on first use.
    // Install an Adwaita one first; its theme name is fixed (custom), so it
    // never switches to the settings.ini theme.
    let theme = gtk::IconTheme::new();
    theme.set_theme_name(Some("Adwaita"));
    // SAFETY: the key and value are what gtk_icon_theme_get_for_display()
    // reads (a GtkIconTheme*, owned by the display for its lifetime).
    unsafe {
        let ptr: *mut gtk::ffi::GtkIconTheme = theme.clone().into_glib_ptr();
        gtk::glib::gobject_ffi::g_object_set_data(
            display.as_ptr() as *mut _,
            c"gtk-icon-theme".as_ptr(),
            ptr as *mut _,
        );
    }
    theme.set_property("display", &display);
}

/// Call from the application's `startup` handler.
pub fn apply_settings() {
    let Some(gtk_settings) = gtk::Settings::default() else {
        return;
    };
    if std::env::var_os("JOTDOWN_SYSTEM_ICONS").is_none() {
        gtk_settings.set_gtk_icon_theme_name(Some("Adwaita"));
    }
    let portals_off = std::env::var("GDK_DEBUG").is_ok_and(|v| v.contains("no-portals"));
    if !portals_off {
        return; // GTK reads settings via the portal itself.
    }

    let Some(source) = gio::SettingsSchemaSource::default() else {
        return;
    };
    let open = |id: &str| source.lookup(id, true).map(|_| gio::Settings::new(id));

    if let Some(iface) = open("org.gnome.desktop.interface") {
        let sync = {
            let gs = gtk_settings.clone();
            move |s: &gio::Settings| {
                let has = |k: &str| s.settings_schema().is_some_and(|sc| sc.has_key(k));
                if has("font-name") {
                    gs.set_gtk_font_name(Some(&s.string("font-name")));
                }
                if has("cursor-blink") {
                    gs.set_gtk_cursor_blink(s.boolean("cursor-blink"));
                }
                if has("cursor-blink-time") {
                    gs.set_gtk_cursor_blink_time(s.int("cursor-blink-time"));
                }
                if has("enable-animations") {
                    gs.set_gtk_enable_animations(s.boolean("enable-animations"));
                }
                if has("font-antialiasing") {
                    let aa = s.string("font-antialiasing");
                    gs.set_gtk_xft_antialias(if aa == "none" { 0 } else { 1 });
                    gs.set_gtk_xft_rgba(Some(if aa == "rgba" {
                        match s.string("font-rgba-order").as_str() {
                            "bgr" => "bgr",
                            "vrgb" => "vrgb",
                            "vbgr" => "vbgr",
                            _ => "rgb",
                        }
                    } else {
                        "none"
                    }));
                }
                if has("font-hinting") {
                    let h = s.string("font-hinting");
                    gs.set_gtk_xft_hinting(if h == "none" { 0 } else { 1 });
                    gs.set_gtk_xft_hintstyle(Some(match h.as_str() {
                        "none" => "hintnone",
                        "slight" => "hintslight",
                        "medium" => "hintmedium",
                        _ => "hintfull",
                    }));
                }
            }
        };
        sync(&iface);
        iface.connect_changed(None, move |s, _| sync(s));
        keep_alive(iface);
    }

    if let Some(wm) = open("org.gnome.desktop.wm.preferences") {
        let gs = gtk_settings.clone();
        let sync = move |s: &gio::Settings| {
            gs.set_gtk_decoration_layout(Some(&s.string("button-layout")));
        };
        sync(&wm);
        wm.connect_changed(Some("button-layout"), move |s, _| sync(s));
        keep_alive(wm);
    }
}

/// GSettings objects must stay alive for their change signals to fire.
fn keep_alive(s: gio::Settings) {
    thread_local! {
        static HELD: std::cell::RefCell<Vec<gio::Settings>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    HELD.with(|h| h.borrow_mut().push(s));
}
