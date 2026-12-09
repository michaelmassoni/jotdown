package io.github.michaelmassoni.jotdown.editor

import uniffi.jotdown_ffi.Span
import uniffi.jotdown_ffi.SpanStyle

/**
 * Markdown analysis over plain JNI (`ffi/src/jni.rs`), for the calls made on
 * every keystroke and when opening a note: about a microsecond of overhead
 * where the UniFFI/JNA binding costs ~80 µs. Same result as
 * `uniffi.jotdown_ffi.analyzeRegion`.
 */
object FastCore {
    init {
        System.loadLibrary("jotdown_ffi")
    }

    /** `[start, end, style, level]` quads, UTF-16 offsets. */
    @JvmStatic
    private external fun analyze(text: String, docStart: Boolean): IntArray

    private val styles = arrayOf(
        null, SpanStyle.Strong, SpanStyle.Emphasis, SpanStyle.Strike, SpanStyle.Code, SpanStyle.CodeBlock,
        SpanStyle.Link, SpanStyle.Image, SpanStyle.Quote, SpanStyle.Syntax, SpanStyle.TaskOpen, SpanStyle.TaskDone,
        SpanStyle.ListMark, SpanStyle.Rule, SpanStyle.Frontmatter, SpanStyle.FmFence, SpanStyle.FmKey,
        SpanStyle.FmTag, SpanStyle.Table,
    )
    private val headings = Array(7) { SpanStyle.Heading(it.toUByte()) }

    /** Live-preview spans of [text]; [docStart] when it begins the note (frontmatter counts). */
    fun spans(text: String, docStart: Boolean = true): List<Span> {
        val q = analyze(text, docStart)
        return List(q.size / 4) { i ->
            val code = q[i * 4 + 2]
            val style = if (code == 0) headings[q[i * 4 + 3].coerceIn(0, 6)] else styles[code]!!
            Span(q[i * 4].toUInt(), q[i * 4 + 1].toUInt(), style)
        }
    }
}
