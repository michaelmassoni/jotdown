package io.github.michaelmassoni.jotdown.editor

import android.text.Editable
import android.text.NoCopySpan
import android.text.SpanWatcher
import android.text.Spannable
import android.text.SpannableStringBuilder
import android.text.TextWatcher
import java.util.IdentityHashMap

/**
 * The note's text buffer: a SpannableStringBuilder that stops Android
 * re-laying out the whole note on every keystroke.
 *
 * When text is inserted, SpannableStringBuilder tells span watchers that
 * every span after the edit "changed" (it moved). DynamicLayout's watcher
 * then re-lays out the paragraph of each metric-affecting span: with live
 * preview that was thousands of reflows per keystroke (650 ms a frame on a
 * 40 KB note, measured with simpleperf). A moved span needs no reflow (the
 * edit's own text-change reflow already covers what changed), so the
 * layout's watcher is wrapped and those notifications are dropped while a
 * replace is in progress. Everything else is passed through.
 *
 * The watcher is found by its class name (an Android internal); if that
 * ever changes, nothing is wrapped and only speed is lost.
 */
class NoteEditable(source: CharSequence) : SpannableStringBuilder(source) {
    private val wrapped = IdentityHashMap<Any, LayoutWatcher>()
    internal var replacing = 0

    override fun replace(start: Int, end: Int, tb: CharSequence?, tbstart: Int, tbend: Int): SpannableStringBuilder {
        replacing++
        try {
            return super.replace(start, end, tb, tbstart, tbend)
        } finally {
            replacing--
        }
    }


    private var batching = 0

    /**
     * Runs [block] (span adds and removes on [start, end)) with the layout
     * and view told once at the end, instead of once per span: each
     * notification re-lays out a paragraph.
     */
    fun batch(start: Int, end: Int, block: () -> Unit) {
        batching++
        try {
            block()
        } finally {
            batching--
        }
        if (batching == 0 && start < end) {
            for (w in wrapped.values.toList()) w.relayout(this, start, minOf(end, length))
        }
    }

    private fun outer(what: Any?): Any? = what?.let { wrapped[it] } ?: what

    override fun setSpan(what: Any?, start: Int, end: Int, flags: Int) {
        if (what is TextWatcher && what is SpanWatcher && what.javaClass.name in WATCHERS) {
            super.setSpan(wrapped.getOrPut(what) { LayoutWatcher(what, this) }, start, end, flags)
        } else {
            super.setSpan(what, start, end, flags)
        }
    }

    override fun removeSpan(what: Any?) {
        super.removeSpan(what?.let { wrapped.remove(it) } ?: what)
    }

    override fun getSpanStart(what: Any?) = super.getSpanStart(outer(what))
    override fun getSpanEnd(what: Any?) = super.getSpanEnd(outer(what))
    override fun getSpanFlags(what: Any?) = super.getSpanFlags(outer(what))

    /** Forwards to DynamicLayout's watcher, minus "span moved" during edits. */
    private class LayoutWatcher(private val inner: Any, private val owner: NoteEditable) :
        TextWatcher, SpanWatcher, NoCopySpan {
        private val text = inner as TextWatcher
        private val spans = inner as SpanWatcher

        override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) =
            text.beforeTextChanged(s, start, count, after)
        override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) =
            text.onTextChanged(s, start, before, count)
        override fun afterTextChanged(s: Editable?) = text.afterTextChanged(s)
        override fun onSpanAdded(s: Spannable?, what: Any?, start: Int, end: Int) {
            if (owner.batching > 0 && what is MdSpan) return
            spans.onSpanAdded(s, what, start, end)
        }
        override fun onSpanRemoved(s: Spannable?, what: Any?, start: Int, end: Int) {
            if (owner.batching > 0 && what is MdSpan) return
            spans.onSpanRemoved(s, what, start, end)
        }
        override fun onSpanChanged(s: Spannable?, what: Any?, ostart: Int, oend: Int, nstart: Int, nend: Int) {
            // Moved by the edit: the text change already re-lays out and redraws what
            // changed. Only live-preview spans are skipped (the cursor, IME and
            // spell-check spans still report).
            if ((owner.replacing > 0 || owner.batching > 0) && what is MdSpan) return
            spans.onSpanChanged(s, what, ostart, oend, nstart, nend)
        }

        /** One re-layout and redraw of [start, end), standing in for a batch of span changes. */
        fun relayout(s: Spannable, start: Int, end: Int) = spans.onSpanChanged(s, Relayout, start, end, start, end)
    }

    /** Makes EditText keep its text in a [NoteEditable]. */
    object Factory : Editable.Factory() {
        override fun newEditable(source: CharSequence): Editable = NoteEditable(source)
    }

    private companion object {
        /** DynamicLayout re-lays out, and TextView redraws, per moved span. */
        val WATCHERS = setOf("android.text.DynamicLayout\$ChangeWatcher", "android.widget.TextView\$ChangeWatcher")
    }
}

/** Stands in for "spans changed here": metric-affecting, so the layout re-measures. */
private object Relayout : android.text.style.MetricAffectingSpan() {
    override fun updateMeasureState(tp: android.text.TextPaint) {}
    override fun updateDrawState(tp: android.text.TextPaint) {}
}
