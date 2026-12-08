//! Inline images: a texture cache filled by background loads, and the size
//! an image is drawn at. `Editor` reserves the room below each image line
//! (a `pixels-below-lines` tag per height) and `NoteView` draws into it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk::{gdk, gio, glib};

/// Tallest an image is drawn, in pixels.
const MAX_HEIGHT: f32 = 480.0;
/// Space between the image and the text above and below it.
pub const PAD: i32 = 6;
/// When this many textures are cached, the finished ones are dropped
/// (visible images simply reload).
const MAX_CACHED: usize = 64;

enum State {
    Loading,
    Ready(gdk::Texture),
    Failed,
}

#[derive(Default)]
pub struct ImageCache {
    textures: Rc<RefCell<HashMap<PathBuf, State>>>,
}

impl ImageCache {
    /// The texture for `path` if it's loaded. Otherwise starts loading it
    /// (once) on a worker thread and calls `done` on the main thread when
    /// it finishes, so the caller can lay the image out.
    pub fn get(&self, path: &Path, done: impl FnOnce() + 'static) -> Option<gdk::Texture> {
        let mut map = self.textures.borrow_mut();
        match map.get(path) {
            Some(State::Ready(t)) => return Some(t.clone()),
            Some(State::Loading | State::Failed) => return None,
            None => {}
        }
        if map.len() >= MAX_CACHED {
            map.retain(|_, s| matches!(s, State::Loading));
        }
        map.insert(path.to_path_buf(), State::Loading);
        drop(map);
        let owned = path.to_path_buf();
        let task = gio::spawn_blocking(move || gdk::Texture::from_filename(&owned).ok());
        let path = path.to_path_buf();
        let textures = self.textures.clone();
        glib::spawn_future_local(async move {
            let state = match task.await.ok().flatten() {
                Some(t) => State::Ready(t),
                None => State::Failed,
            };
            textures.borrow_mut().insert(path, state);
            done();
        });
        None
    }
}

/// The size to draw `tex` at in a text column `column` pixels wide: its
/// natural size, shrunk to fit the column and `MAX_HEIGHT`.
pub fn display_size(tex: &gdk::Texture, column: i32) -> (f32, f32) {
    use gtk::prelude::*;
    let (w, h) = (tex.width().max(1) as f32, tex.height().max(1) as f32);
    let scale = (column as f32 / w).min(MAX_HEIGHT / h).min(1.0);
    ((w * scale).round(), (h * scale).round())
}
