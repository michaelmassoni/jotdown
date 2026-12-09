//! Direct JNI entry point for the per-keystroke analysis call. UniFFI's
//! Kotlin bindings go through JNA, which costs ~80 µs a call (it marshals a
//! status structure by reflection); this costs about a microsecond. Kotlin
//! side: `io.github.michaelmassoni.jotdown.editor.FastCore`.

use crate::SpanStyle;
use jni_sys::{JNIEnv, jboolean, jclass, jint, jintArray, jsize, jstring};
use jotdown_core::markdown;

/// [`SpanStyle`] as a number; Kotlin's `FastCore` decodes the same order.
pub(crate) fn style_code(s: SpanStyle) -> (i32, i32) {
    use SpanStyle as S;
    match s {
        S::Heading { level } => (0, i32::from(level)),
        S::Strong => (1, 0),
        S::Emphasis => (2, 0),
        S::Strike => (3, 0),
        S::Code => (4, 0),
        S::CodeBlock => (5, 0),
        S::Link => (6, 0),
        S::Image => (7, 0),
        S::Quote => (8, 0),
        S::Syntax => (9, 0),
        S::TaskOpen => (10, 0),
        S::TaskDone => (11, 0),
        S::ListMark => (12, 0),
        S::Rule => (13, 0),
        S::Frontmatter => (14, 0),
        S::FmFence => (15, 0),
        S::FmKey => (16, 0),
        S::FmTag => (17, 0),
        S::Table => (18, 0),
    }
}

/// Spans of `text` as `[start, end, style, level]` quads, offsets in UTF-16.
pub(crate) fn pack(text: &str, doc_start: bool) -> Vec<i32> {
    let spans = crate::convert(text, markdown::analyze_region(text, doc_start));
    let mut out = Vec::with_capacity(spans.len() * 4);
    for s in spans {
        let (code, level) = style_code(s.style);
        out.extend_from_slice(&[s.start as i32, s.end as i32, code, level]);
    }
    out
}

/// `FastCore.analyze(text: String, docStart: Boolean): IntArray`.
///
/// # Safety
/// Called by the JVM with a valid `env` and a non-null `text`.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_michaelmassoni_jotdown_editor_FastCore_analyze(
    env: *mut JNIEnv,
    _class: jclass,
    text: jstring,
    doc_start: jboolean,
) -> jintArray {
    // SAFETY: the JVM passes a valid env; every function pointer used is
    // part of the JNI 1.2+ function table, which Android always provides.
    unsafe {
        let f = &**env;
        let len = (f.v1_1.GetStringLength)(env, text);
        let chars = (f.v1_2.GetStringCritical)(env, text, std::ptr::null_mut());
        if chars.is_null() {
            return std::ptr::null_mut();
        }
        // Lone surrogates become U+FFFD: still one UTF-16 unit, so offsets match.
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(chars, len as usize));
        (f.v1_2.ReleaseStringCritical)(env, text, chars);
        let packed = pack(&s, doc_start);
        let arr = (f.v1_1.NewIntArray)(env, packed.len() as jsize);
        if !arr.is_null() {
            (f.v1_1.SetIntArrayRegion)(env, arr, 0, packed.len() as jsize, packed.as_ptr() as *const jint);
        }
        arr
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_matches_uniffi_spans() {
        let t = "# 😀 Head\n\n**b** [l](x.md)\n- [ ] task\n";
        let spans = crate::analyze_region(t.to_string(), true);
        let packed = pack(t, true);
        assert_eq!(packed.len(), spans.len() * 4);
        for (q, s) in packed.chunks(4).zip(&spans) {
            assert_eq!((q[0], q[1]), (s.start as i32, s.end as i32));
            assert_eq!((q[2], q[3]), style_code(s.style));
        }
    }
}
