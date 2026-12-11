package io.github.michaelmassoni.jotdown.editor

import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.text.Editable
import android.text.Spannable
import android.text.Spanned
import android.text.TextUtils
import android.text.TextWatcher
import android.widget.EditText
import io.github.michaelmassoni.jotdown.NoteSession
import uniffi.jotdown_ffi.Span
import uniffi.jotdown_ffi.SpanStyle

/**
 * Live preview for an [EditText], the Android twin of the Linux editor's
 * tagging (`linux/src/editor.rs`):
 *
 * - core's spans ([uniffi.jotdown_ffi.analyze]) become styling spans
 *   ([MdSpan]); hideable syntax, checkboxes, bullets and rules also get a
 *   marker span;
 * - off the cursor line, markers get [Drawn] replacements: syntax shrinks
 *   to nothing, `[ ]` becomes a checkbox, `-` a bullet, `---` a rule. The
 *   cursor line shows its markdown;
 * - an edit marks a dirty range; on the next frame only the affected
 *   top-level block is re-analysed (grown with the same rules as Linux:
 *   never start or stop inside a code block, quote, table or frontmatter,
 *   and a changed fence restyles to the end).
 */
class Restyler(private val edit: EditText, var palette: Palette, private val isLoading: () -> Boolean) {
    /** Off for very long notes (see NoteSession.LIVE_PREVIEW_MAX): plain text, no restyling. */
    var enabled = true
    private val main = Handler(Looper.getMainLooper())
    private var pendStart = -1
    private var pendEnd = -1
    private var fenceDirty = false
    /** A line break was added or removed: the block after the edit may change meaning too. */
    private var breakDirty = false
    private var wasBlank = false
    private var posted = false
    private val runPending = Runnable {
        posted = false
        restylePending()
    }

    /** Marks the revealed (cursor) line; moves with edits. */
    private val reveal = Any()
    /** The cursor, for list markers (shown as markdown only while it's on them); -1: none. */
    var caret = -1
    /** What shows as markdown because the cursor is on it (see [caretKey]). */
    private var caretMarker: List<Int> = emptyList()

    /** Whether the cursor is on the list marker [a, b] (either end counts). */
    private fun touched(a: Int, b: Int) = caret in a..b

    /** The region the last [restylePending] redid (for tests). */
    var lastRegion: Pair<Int, Int>? = null

    val watcher = object : TextWatcher {
        override fun beforeTextChanged(s: CharSequence, start: Int, count: Int, after: Int) {
            if (isLoading()) return
            // Deleting or replacing on a fence line may open or close a block.
            if (linesHaveDelimiter(s, start, start + count)) fenceDirty = true
            if (TextUtils.indexOf(s, '\n', start, start + count) >= 0) breakDirty = true
            wasBlank = lineBlank(s, start)
        }

        override fun onTextChanged(s: CharSequence, start: Int, before: Int, count: Int) {
            if (isLoading()) return
            // A line break added, or a line turning blank or not, splits or joins blocks.
            if (TextUtils.indexOf(s, '\n', start, start + count) >= 0 || lineBlank(s, start) != wasBlank) breakDirty = true
            if (linesHaveDelimiter(s, start, start + count) ||
                TextUtils.indexOf(s, "```", start, start + count) >= 0 ||
                TextUtils.indexOf(s, "~~~", start, start + count) >= 0
            ) {
                fenceDirty = true
            }
            val delta = count - before
            if (pendStart < 0) {
                pendStart = start
                pendEnd = start + count
            } else {
                if (pendStart > start + before) pendStart += delta else pendStart = minOf(pendStart, start)
                pendEnd = if (pendEnd > start) maxOf(pendEnd + delta, start + count) else maxOf(pendEnd, start + count)
            }
        }

        override fun afterTextChanged(s: Editable) {
            if (isLoading() || posted || !enabled) return
            posted = true
            main.post(runPending)
        }
    }

    // ------------------------------------------------------------ apply ----

    /** A span to place: what, where, flags, and an identity for diffing against what's there. */
    private class Planned(val obj: Any, val a: Int, val b: Int, val flags: Int) {
        val key = SpanKey(keyOf(obj), a, b)
    }

    /** Adds styling and marker spans for [spans] (offsets relative to [base]) to [text]. */
    fun applySpans(text: Spannable, spans: List<Span>, base: Int = 0) {
        for (p in planStyle(text, spans, base)) text.setSpan(p.obj, p.a, p.b, p.flags)
    }

    private fun planStyle(text: CharSequence, spans: List<Span>, base: Int): List<Planned> {
        val p = palette
        val out = ArrayList<Planned>(spans.size + 8)
        for (s in spans) {
            val a = base + s.start.toInt()
            val b = base + s.end.toInt()
            if (a >= b || b > text.length) continue
            fun set(span: Any) { out += Planned(span, a, b, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE) }
            // Block-wide spans go first when drawing (highest priority), so styles
            // inside them (a frontmatter key, a link in a quote) win.
            fun setBlock(span: Any) {
                out += Planned(span, a, b, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE or (BLOCK_PRIORITY shl Spanned.SPAN_PRIORITY_SHIFT))
            }
            when (val st = s.style) {
                is SpanStyle.Heading -> setBlock(HeadingSpan(st.level.toInt()))
                SpanStyle.Strong -> set(StrongSpan())
                SpanStyle.Emphasis -> set(EmphasisSpan())
                SpanStyle.Strike -> set(StrikeSpan())
                SpanStyle.Code -> set(CodeSpan(p.codeBg))
                SpanStyle.CodeBlock -> setBlock(CodeBlockSpan(p.codeBg))
                SpanStyle.Link -> set(LinkSpan(p.accent))
                SpanStyle.Image -> {
                    set(MutedSpan(p.muted))
                    set(EmphasisSpan())
                    // Alone on its line: shown as the picture off the cursor line.
                    val ls = lineStart(text, a)
                    if (text.subSequence(ls, lineEnd(text, ls)).toString().trim().length == b - a) set(ImageMark())
                }
                SpanStyle.Quote -> setBlock(QuoteSpan(p.quoteBar, p.muted, p.density))
                SpanStyle.Syntax -> set(SyntaxMark(p.muted))
                SpanStyle.TaskOpen -> set(TaskMark(false))
                SpanStyle.TaskDone -> { set(TaskMark(true)); set(MutedSpan(p.muted)) }
                SpanStyle.ListMark -> {
                    set(MutedSpan(p.muted))
                    if (text[a] == '-' || text[a] == '*' || text[a] == '+') set(BulletMark())
                }
                SpanStyle.Rule -> set(RuleMark())
                SpanStyle.Frontmatter -> { set(BlockMark(BlockMark.Kind.Frontmatter)); setBlock(MutedSpan(p.muted)) }
                SpanStyle.FmFence -> set(MutedSpan(p.muted))
                SpanStyle.FmKey -> set(AccentSpan(p.accent))
                SpanStyle.FmTag -> set(AccentSpan(p.accent, p.tagBg))
                SpanStyle.Table -> { setBlock(TableSpan()); set(BlockMark(BlockMark.Kind.Table)) }
            }
        }
        return out
    }

    /** The [Drawn] replacements for planned markers, except on lines in [skip] (as [applyDrawn]). */
    private fun planDrawn(text: CharSequence, style: List<Planned>, skip: IntRange?): List<Planned> {
        val p = palette
        val out = ArrayList<Planned>()
        val rules = style.filter { it.obj is RuleMark }.map { it.a to it.b }.toSet()
        // A task's "- " (syntax) ends where its "[ ]" starts; they reveal together.
        val tasks = style.filter { it.obj is TaskMark }.associateBy { it.a }
        val prefixes = style.filter { it.obj is SyntaxMark && it.b in tasks }.associateBy { it.b }
        // Inline elements by start and end, to find which one a marker belongs to.
        val elements = style.filter { isInlineElement(it.obj) }
        val byStart = elements.groupBy { it.a }
        val byEnd = elements.groupBy { it.b }
        for (m in style) {
            // List markers go by the cursor, not by the revealed line.
            when (val o = m.obj) {
                is TaskMark -> {
                    if (!touched(prefixes[m.a]?.a ?: m.a, m.b)) out += Planned(CheckboxSpan(o.done), m.a, m.b, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
                    continue
                }
                is BulletMark -> {
                    if (!touched(m.a, m.a + 1)) out += Planned(BulletSpan(), m.a, m.a + 1, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
                    continue
                }
                is SyntaxMark -> {
                    val t = tasks[m.b]
                    if (t != null) {
                        if (!touched(m.a, t.b)) out += Planned(MarkerHiddenSpan(), m.a, m.b, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
                        continue
                    }
                    // Inline syntax goes by the cursor too (see InlineHiddenSpan).
                    val owner = ((byStart[m.a] ?: emptyList()) + (byEnd[m.b] ?: emptyList()))
                        .filter { it.a <= m.a && m.b <= it.b }
                        .minByOrNull { it.b - it.a }
                    if (owner != null) {
                        if (!touched(owner.a, owner.b)) out += Planned(InlineHiddenSpan(), m.a, m.b, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
                        continue
                    }
                }
            }
            if (skip != null && m.a in skip) continue
            when (val o = m.obj) {
                is SyntaxMark -> if (TextUtils.indexOf(text, '\n', m.a, m.b) < 0) {
                    val d = if ((m.a to m.b) in rules) RuleSpan() else HiddenSpan()
                    out += Planned(d, m.a, m.b, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
                }
                is BlockMark -> if (o.kind == BlockMark.Kind.Table && (skip == null || m.b <= skip.first || m.a > skip.last)) {
                    out += planTable(text, m.a, m.b)
                }
                is ImageMark -> imageFor(text, m.a)?.let { bmp ->
                    val ls = lineStart(text, m.a)
                    out += Planned(ImageLineSpan(bmp, imagePad()), ls, lineEnd(text, ls), Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
                    out += Planned(HiddenSpan(), m.a, m.b, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
                }
            }
        }
        return out
    }

    /**
     * Makes the live-preview spans inside [s, end) exactly [planned], touching
     * only what differs. Every span change on a shown EditText re-lays out
     * its paragraph, and after a keystroke most spans are already right
     * (they moved with the text), so this is much cheaper than redoing all.
     */
    private fun sync(e: Editable, s: Int, end: Int, planned: List<Planned>) {
        val have = HashMap<SpanKey, ArrayDeque<Any>>()
        for (sp in e.getSpans(s, end, MdSpan::class.java)) {
            val a = e.getSpanStart(sp)
            val b = e.getSpanEnd(sp)
            if (a >= s && b <= end) have.getOrPut(SpanKey(keyOf(sp), a, b)) { ArrayDeque() }.addLast(sp)
        }
        val add = ArrayList<Planned>()
        for (p in planned) {
            val same = have[p.key]?.removeFirstOrNull()
            if (same == null) add += p
        }
        if (add.isEmpty() && have.values.all { it.isEmpty() }) return
        val apply = {
            for (rest in have.values) for (sp in rest) e.removeSpan(sp)
            for (p in add) e.setSpan(p.obj, p.a, p.b, p.flags)
        }
        // One re-layout for the whole region instead of one per span.
        if (e is NoteEditable) e.batch(s, end, apply) else apply()
    }

    /** Adds [Drawn] replacements for markers in [from, to), except on lines in [skip]. */
    fun applyDrawn(text: Spannable, from: Int, to: Int, skip: IntRange?) {
        fun skipped(a: Int) = skip != null && a in skip
        for (m in text.getSpans(from, to, SyntaxMark::class.java)) {
            val a = text.getSpanStart(m)
            val b = text.getSpanEnd(m)
            if (a < from || b > to || skipped(a) || TextUtils.indexOf(text, '\n', a, b) >= 0) continue
            // A task's "- " or inline syntax: see syncMarkers.
            if (taskAt(text, b) != null || ownerOf(text, a, b) != null) continue
            val rule = text.getSpans(a, b, RuleMark::class.java).any { text.getSpanStart(it) == a && text.getSpanEnd(it) == b }
            text.setSpan(if (rule) RuleSpan() else HiddenSpan(), a, b, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
        }
        for (m in text.getSpans(from, to, BlockMark::class.java)) {
            val a = text.getSpanStart(m)
            val b = text.getSpanEnd(m)
            if (m.kind != BlockMark.Kind.Table || a < from || b > to || (skip != null && b > skip.first && a <= skip.last)) continue
            for (p in planTable(text, a, b)) text.setSpan(p.obj, p.a, p.b, p.flags)
        }
        for (m in text.getSpans(from, to, ImageMark::class.java)) {
            val a = text.getSpanStart(m)
            if (a < from || skipped(a)) continue
            val bmp = imageFor(text, a) ?: continue
            val ls = lineStart(text, a)
            text.setSpan(ImageLineSpan(bmp, imagePad()), ls, lineEnd(text, ls), Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            text.setSpan(HiddenSpan(), a, text.getSpanEnd(m), Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
        }
        syncMarkers(text, from, to)
    }

    /** The task marker starting at [a], if any. */
    private fun taskAt(text: Spanned, a: Int): TaskMark? =
        text.getSpans(a, a, TaskMark::class.java).firstOrNull { text.getSpanStart(it) == a }

    /** The "- " before the task marker starting at [a], if any. */
    private fun prefixOf(text: Spanned, a: Int): SyntaxMark? =
        text.getSpans(lineStart(text, a), a, SyntaxMark::class.java).firstOrNull { text.getSpanEnd(it) == a }

    /**
     * The inline element (bold, code, link...) the syntax [a, b) belongs to:
     * the smallest one containing it that starts or ends with it (as
     * `core::markdown::inline_markers`), or null for block syntax.
     */
    private fun ownerOf(text: Spanned, a: Int, b: Int): IntRange? {
        var best: IntRange? = null
        for (s in text.getSpans(a, b, MdSpan::class.java)) {
            if (!isInlineElement(s)) continue
            val sa = text.getSpanStart(s)
            val sb = text.getSpanEnd(s)
            if (sa <= a && b <= sb && (sa == a || sb == b) && (best == null || sb - sa < best.last - best.first)) best = sa..sb
        }
        return best
    }

    /**
     * Draws the list markers in [from, to) (checkboxes, bullets, a task's
     * "- " hidden) unless the cursor is on them, and hides inline syntax
     * unless the cursor is in its element, adding or removing only what
     * differs.
     */
    private fun syncMarkers(text: Spannable, from: Int, to: Int) {
        fun <T : MarkerDrawn> want(a: Int, b: Int, on: Boolean, cls: Class<T>, make: () -> T) {
            val have = text.getSpans(a, b, cls).filter { text.getSpanStart(it) == a && text.getSpanEnd(it) == b }
            if (on && have.isEmpty()) text.setSpan(make(), a, b, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            if (!on) for (h in have) text.removeSpan(h)
        }
        val apply = {
            for (m in text.getSpans(from, to, TaskMark::class.java)) {
                val a = text.getSpanStart(m)
                val b = text.getSpanEnd(m)
                if (a < from) continue
                val prefix = prefixOf(text, a)
                val pa = prefix?.let { text.getSpanStart(it) } ?: a
                val on = !touched(pa, b)
                want(a, b, on, CheckboxSpan::class.java) { CheckboxSpan(m.done) }
                if (prefix != null) want(pa, a, on, MarkerHiddenSpan::class.java) { MarkerHiddenSpan() }
            }
            for (m in text.getSpans(from, to, BulletMark::class.java)) {
                val a = text.getSpanStart(m)
                if (a < from) continue
                // Only the marker character; the space after it stays text.
                want(a, a + 1, !touched(a, a + 1), BulletSpan::class.java) { BulletSpan() }
            }
            for (m in text.getSpans(from, to, SyntaxMark::class.java)) {
                val a = text.getSpanStart(m)
                val b = text.getSpanEnd(m)
                if (a < from || b > to) continue
                val owner = ownerOf(text, a, b) ?: continue
                want(a, b, !touched(owner.first, owner.last), InlineHiddenSpan::class.java) { InlineHiddenSpan() }
            }
        }
        if (text is NoteEditable) text.batch(from, to, apply) else apply()
    }

    /**
     * What on the line [line] shows as markdown because the cursor is on it:
     * the list marker's start and the inline elements' bounds. When this
     * changes, [syncMarkers] redoes the line.
     */
    private fun caretKey(text: Spanned, line: IntRange): List<Int> {
        val key = ArrayList<Int>()
        for (m in text.getSpans(line.first, line.last, TaskMark::class.java)) {
            val a = text.getSpanStart(m)
            val pa = prefixOf(text, a)?.let { text.getSpanStart(it) } ?: a
            if (touched(pa, text.getSpanEnd(m))) key += pa
        }
        for (m in text.getSpans(line.first, line.last, BulletMark::class.java)) {
            val a = text.getSpanStart(m)
            if (touched(a, a + 1)) key += a
        }
        for (m in text.getSpans(line.first, line.last, SyntaxMark::class.java)) {
            val owner = ownerOf(text, text.getSpanStart(m), text.getSpanEnd(m)) ?: continue
            if (touched(owner.first, owner.last)) {
                key += owner.first
                key += owner.last
            }
        }
        return key
    }

    /** Removes drawn spans in [from, to), except list markers (see [syncMarkers]). */
    private fun removeDrawn(text: Spannable, from: Int, to: Int) {
        for (d in text.getSpans(from, to, Drawn::class.java)) {
            if (d !is MarkerDrawn && text.getSpanStart(d) >= from && text.getSpanEnd(d) <= to) text.removeSpan(d)
        }
    }

    /** Sets the revealed line to the one containing [offset] (no drawn spans there). */
    fun setRevealed(text: Spannable, offset: Int) {
        val r = revealFor(text, offset)
        caret = offset
        caretMarker = caretKey(text, r)
        removeDrawn(text, r.first, r.last)
        syncMarkers(text, r.first, r.last)
        text.setSpan(reveal, r.first, r.last, Spanned.SPAN_INCLUSIVE_INCLUSIVE)
    }

    // ------------------------------------------------------------ tables ----

    /**
     * Drawn spans for the table whose markdown is [a, b): each source line
     * gets a [TableRowSpan] (its drawn row's height; the delimiter line a thin
     * gap) and its text is shrunk away. Line breaks needn't be hidden: the
     * row span sets the line's height outright.
     */
    private fun planTable(text: CharSequence, a: Int, b: Int): List<Planned> {
        val start = lineStart(text, a)
        val end = lineEnd(text, lineStart(text, maxOf(a, b - 1)))
        val geom = TableGeometry.of(text.subSequence(start, end).toString(), imageWidth(), edit.paint, palette)
            ?: return emptyList()
        val out = ArrayList<Planned>()
        var ls = start
        var i = 0
        while (true) {
            val le = lineEnd(text, ls)
            val row = when (i) {
                0 -> 0
                1 -> -1
                else -> i - 1
            }
            if (row < geom.rowHeights.size && le > ls) {
                out += Planned(TableRowSpan(geom, row, edit.lineSpacingMultiplier), ls, le, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
                out += Planned(HiddenSpan(), ls, le, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            }
            if (le >= end) break
            ls = le + 1
            i++
        }
        return out
    }

    // ------------------------------------------------------------ images ----

    /** The note and its vault, for resolving inline images; null: images stay markdown. */
    var imageContext: Pair<String, String>? = null

    private fun imagePad() = (6 * palette.density).toInt()

    /** Images fit the text width (the screen's, so the decoded size doesn't depend on layout timing). */
    private fun imageWidth(): Int {
        val pad = edit.paddingLeft + edit.paddingRight
        return (edit.resources.displayMetrics.widthPixels - pad).coerceAtLeast(64)
    }

    /** The picture for the image whose markdown starts at [a], or null while it loads. */
    private fun imageFor(text: CharSequence, a: Int): android.graphics.Bitmap? {
        val (note, vault) = imageContext ?: return null
        val ls = lineStart(text, a)
        val line = text.subSequence(ls, lineEnd(text, ls)).toString()
        return Images.lookup(line, note, vault, imageWidth()) { restyleImageLines() }
    }

    /** An image finished loading: redo the lines holding images (there are few). */
    private fun restyleImageLines() {
        val e = edit.text ?: return
        for (m in e.getSpans(0, e.length, ImageMark::class.java)) {
            val a = e.getSpanStart(m)
            if (a < 0) continue
            val ls = lineStart(e, a)
            restyleRange(e, ls, lineEnd(e, ls))
        }
    }

    /** Whether the link [a, b) shows as markdown (the cursor is in it), so a tap edits it instead of opening it. */
    fun linkRevealed(a: Int, b: Int): Boolean = touched(a, b)

    private fun revealedRange(text: Spannable): IntRange? {
        val a = text.getSpanStart(reveal)
        if (a < 0) return null
        return revealFor(text, a)
    }

    /**
     * What shows as markdown around [offset]: its line, or the whole table
     * when it's in one (tables switch between drawn and raw as a block, as on Linux).
     */
    private fun revealFor(text: Spanned, offset: Int): IntRange {
        val ls = lineStart(text, offset)
        val table = text.getSpans(ls, ls + 1, BlockMark::class.java).firstOrNull {
            it.kind == BlockMark.Kind.Table && text.getSpanStart(it) <= ls && text.getSpanEnd(it) > ls
        }
        if (table != null) {
            val a = lineStart(text, text.getSpanStart(table))
            return a..lineEnd(text, lineStart(text, text.getSpanEnd(table) - 1))
        }
        return ls..lineEnd(text, ls)
    }

    // --------------------------------------------------------- cursor line ----

    /** The cursor moved: show markdown on its line, draw the line it left. */
    fun onSelectionChanged() {
        if (!enabled) return
        if (isLoading()) return
        val e = edit.text ?: return
        val sel = edit.selectionEnd.coerceIn(0, e.length)
        caret = sel
        val now = revealFor(e, sel)
        val old = revealedRange(e)
        val marker = caretKey(e, now)
        val oldMarker = caretMarker
        caretMarker = marker
        if (old != null && old.first == now.first) {
            // Same line: list markers and inline syntax still follow the cursor.
            if (marker != oldMarker) syncMarkers(e, now.first, now.last)
            return
        }
        e.removeSpan(reveal)
        if (old != null) applyDrawn(e, old.first, old.last, now)
        removeDrawn(e, now.first, now.last)
        syncMarkers(e, now.first, now.last)
        e.setSpan(reveal, now.first, now.last, Spanned.SPAN_INCLUSIVE_INCLUSIVE)
    }

    // -------------------------------------------------- background styling ----

    /** Marks text not yet styled (a long note's tail), shrinking as styling proceeds. */
    private val unstyled = Any()
    /** Next offset to style inside the visible area, or -1. */
    private var visPos = -1
    private var visEnd = -1
    private val styleStep = Runnable { styleSome() }
    private val onScroll = android.view.ViewTreeObserver.OnScrollChangedListener { noteVisible() }

    /**
     * Styles [from, end) in the background: a few self-contained blocks per
     * frame (span changes on a long shown text are slow, so they're spread
     * out), whatever is on screen first, then on down from [from].
     */
    fun styleLater(from: Int) {
        if (!enabled) return
        val e = edit.text ?: return
        if (from >= e.length) return
        e.setSpan(unstyled, from, e.length, Spanned.SPAN_EXCLUSIVE_INCLUSIVE)
        edit.viewTreeObserver.addOnScrollChangedListener(onScroll)
        noteVisible()
        main.post(styleStep)
    }

    private fun noteVisible() {
        val layout = edit.layout ?: return
        val top = layout.getLineForVertical(edit.scrollY)
        val bottom = layout.getLineForVertical(edit.scrollY + edit.height)
        visPos = layout.getLineStart(top)
        visEnd = layout.getLineEnd(bottom)
        main.removeCallbacks(styleStep)
        main.post(styleStep)
    }

    private fun styleSome() {
        val e = edit.text ?: return
        var a = e.getSpanStart(unstyled)
        if (a < 0) return
        val t0 = SystemClock.elapsedRealtimeNanos()
        while (SystemClock.elapsedRealtimeNanos() - t0 < STYLE_BUDGET_NS && a < e.length) {
            val onScreen = visPos in a until visEnd
            val at = if (onScreen) visPos else a
            val (s, end) = region(e, at, minOf(at + STYLE_SLICE, e.length), fence = false, breaks = false)
            restyleRange(e, s, end)
            if (onScreen) visPos = end + 1 else a = end + 1
        }
        if (a >= e.length) {
            e.removeSpan(unstyled)
            edit.viewTreeObserver.removeOnScrollChangedListener(onScroll)
            NoteSession.perf { "background styling done" }
        } else {
            e.setSpan(unstyled, a, e.length, Spanned.SPAN_EXCLUSIVE_INCLUSIVE)
            main.post(styleStep)
        }
    }

    /** Stops background styling (the note is closing or being replaced). */
    fun cancelBackground() {
        main.removeCallbacks(styleStep)
        edit.viewTreeObserver.removeOnScrollChangedListener(onScroll)
        edit.text?.removeSpan(unstyled)
    }

    // ----------------------------------------------------------- restyle ----

    /** Re-analyses the dirty region now (normally run on the next frame). */
    fun restylePending() {
        if (pendStart < 0) return
        val e = edit.text ?: return
        val t0 = SystemClock.elapsedRealtimeNanos()
        val (s, end) = region(e, pendStart.coerceIn(0, e.length), pendEnd.coerceIn(0, e.length), fenceDirty, breakDirty)
        pendStart = -1
        pendEnd = -1
        fenceDirty = false
        breakDirty = false
        lastRegion = s to end
        NoteSession.perf { "  region ${(SystemClock.elapsedRealtimeNanos() - t0) / 1000} µs" }
        restyleRange(e, s, end)
        NoteSession.perf { "restyle ${end - s} chars: ${(SystemClock.elapsedRealtimeNanos() - t0) / 1000} µs" }
    }

    /** Removes and re-adds all live-preview spans for whole lines [s, end). */
    fun restyleRange(e: Editable, s: Int, end: Int) {
        val t0 = SystemClock.elapsedRealtimeNanos()
        val text = e.subSequence(s, end).toString()
        val spans = FastCore.spans(text, s == 0)
        val t1 = SystemClock.elapsedRealtimeNanos()
        // A code block still open at the region's end (no closing fence yet)
        // runs on to the end of the note: restyle all of that.
        if (end < e.length && opensPastEnd(text, spans)) return restyleRange(e, s, e.length)
        val style = planStyle(e, spans, s)
        val planned = style + planDrawn(e, style, revealedRange(e))
        val t2 = SystemClock.elapsedRealtimeNanos()
        sync(e, s, end, planned)
        val t3 = SystemClock.elapsedRealtimeNanos()
        NoteSession.perf { "  analyze ${(t1 - t0) / 1000} (${spans.size} spans) plan ${(t2 - t1) / 1000} sync ${(t3 - t2) / 1000} µs" }
    }

    /** Restyles everything from scratch (after a palette change: same spans, new colours). */
    fun restyleAll(e: Editable) {
        for (sp in e.getSpans(0, e.length, MdSpan::class.java)) e.removeSpan(sp)
        restyleRange(e, 0, e.length)
    }

    /** Whether a code block reaches the end of [text] without a closing fence. */
    private fun opensPastEnd(text: String, spans: List<Span>): Boolean {
        val block = spans.lastOrNull { it.style == SpanStyle.CodeBlock && it.end.toInt() == text.trimEnd('\n').length }
            ?: return false
        val lastLine = lineStart(text, block.end.toInt())
        val closed = lastLine > block.start.toInt() && isDelimiter(text, lastLine, lineEnd(text, lastLine))
        return !closed
    }

    /** Toggles the task marker `[ ]`/`[x]` starting at [start]. */
    fun toggleTask(start: Int, done: Boolean) {
        val e = edit.text ?: return
        e.replace(start + 1, start + 2, if (done) " " else "x")
    }

    /**
     * Grows [from, to) to a self-contained region of whole lines: never
     * starting or stopping inside a multi-line block, covering whole
     * top-level blocks (Linux `restyle_pending`).
     */
    private fun region(e: Editable, from: Int, to: Int, fence: Boolean, breaks: Boolean): Pair<Int, Int> {
        var s = lineStart(e, from)
        var last = lineStart(e, to)
        val lastLine = lineStart(e, e.length)
        fun prev(l: Int) = lineStart(e, l - 1)
        fun next(l: Int) = lineEnd(e, l) + 1
        // Character checks, not subSequence: that copies every span on the line too.
        fun blank(l: Int): Boolean {
            val end = lineEnd(e, l)
            for (i in l until end) if (!e[i].isWhitespace()) return false
            return true
        }
        fun has(l: Int, cls: Class<*>, kind: BlockMark.Kind? = null): Boolean =
            e.getSpans(l, l + 1, cls).any {
                (kind == null || (it as BlockMark).kind == kind) && e.getSpanStart(it) <= l && e.getSpanEnd(it) > l
            }
        fun shares(a: Int, b: Int) =
            (has(a, QuoteSpan::class.java) && has(b, QuoteSpan::class.java)) ||
                BlockMark.Kind.entries.any { k -> has(a, BlockMark::class.java, k) && has(b, BlockMark::class.java, k) }
        val cb = CodeBlockSpan::class.java
        fun gluedUp(l: Int) = l > 0 && (has(prev(l), cb) || shares(prev(l), l))
        fun gluedDown(l: Int) = l < lastLine && (has(next(l), cb) || shares(l, next(l)))
        fun topLevel(l: Int) = !blank(l) && e[l] != ' ' && e[l] != '\t'
        fun blockStartsAt(l: Int) = l > 0 && blank(prev(l)) && topLevel(l)

        var budgetUp = MAX_EXPAND
        var budgetDown = MAX_EXPAND
        var nextTaken = false
        while (true) {
            val s1 = s
            val last1 = last
            while (true) {
                val s0 = s
                while (s > 0 && gluedUp(s)) s = prev(s)
                while (s > 0 && budgetUp > 0 && !blockStartsAt(s) && !gluedUp(s)) {
                    s = prev(s)
                    budgetUp--
                }
                if (s == s0 || budgetUp == 0) break
            }
            if (fence) {
                if (e.subSequence(0, lineEnd(e, 0)).toString().trimEnd() == "---") s = 0
                last = lastLine
            } else {
                while (true) {
                    val l0 = last
                    while (last < lastLine && gluedDown(last)) last = next(last)
                    while (last < lastLine && budgetDown > 0 && !blockStartsAt(next(last)) && !gluedDown(last)) {
                        last = next(last)
                        budgetDown--
                    }
                    if (last == l0 || budgetDown == 0) break
                }
                // A line break added or removed can change how the next block
                // reads (a lazy continuation split off, a setext underline):
                // take in that block too, once.
                if (breaks && !nextTaken && last < lastLine) {
                    nextTaken = true
                    while (last < lastLine && blank(next(last))) last = next(last)
                    if (last < lastLine) last = next(last)
                }
            }
            // Old styling that crosses the edges (a setext heading whose
            // underline just changed, a block the rules above didn't see)
            // must be redone whole: grow over it, then apply the rules again.
            val end = lineEnd(e, last)
            for (sp in e.getSpans(s, s, MdSpan::class.java)) {
                val a = e.getSpanStart(sp)
                if (a < s && e.getSpanEnd(sp) > s) s = lineStart(e, a)
            }
            for (sp in e.getSpans(end, end, MdSpan::class.java)) {
                val b = e.getSpanEnd(sp)
                if (b > end && e.getSpanStart(sp) < end) last = lineStart(e, b - 1)
            }
            // An unclosed code block above, separated only by blank lines (its
            // span stops before them), still swallows everything below it.
            var p = s
            while (p > 0 && blank(prev(p))) p = prev(p)
            if (p > 0 && p != s) {
                val q = prev(p)
                e.getSpans(q, q + 1, cb).firstOrNull { e.getSpanStart(it) <= q && e.getSpanEnd(it) > q }?.let { block ->
                    val bs = e.getSpanStart(block)
                    val ll = lineStart(e, e.getSpanEnd(block) - 1)
                    if (!(ll > bs && isDelimiter(e, ll, lineEnd(e, ll)))) s = lineStart(e, bs)
                }
            }
            if (s == s1 && last == last1) break
        }
        return s to lineEnd(e, last)
    }

    private fun lineBlank(s: CharSequence, at: Int): Boolean {
        val a = lineStart(s, at.coerceIn(0, s.length))
        return TextUtils.isGraphic(s.subSequence(a, lineEnd(s, a))).not()
    }

    private fun linesHaveDelimiter(s: CharSequence, from: Int, to: Int): Boolean {
        var l = lineStart(s, from.coerceIn(0, s.length))
        val stop = to.coerceIn(0, s.length)
        while (true) {
            val end = lineEnd(s, l)
            if (isDelimiter(s, l, end)) return true
            if (end >= stop || end >= s.length) return false
            l = end + 1
        }
    }

    /** A code fence, or `---`/`...` when the note starts with frontmatter (Linux `is_delimiter`). */
    private fun isDelimiter(s: CharSequence, a: Int, b: Int): Boolean {
        val line = s.subSequence(a, b).toString()
        val t = line.trimStart()
        if (line.length - t.length < 4 && (t.startsWith("```") || t.startsWith("~~~"))) return true
        val trimmed = line.trimEnd()
        return (trimmed == "---" || trimmed == "...") && s.subSequence(0, lineEnd(s, 0)).toString().trimEnd() == "---"
    }

    companion object {
        /** Cap on how far a local restyle grows each way (lines), as on Linux. */
        const val MAX_EXPAND = 300
        private const val BLOCK_PRIORITY = 200
        /** Background styling: work per frame, and the text taken per step. */
        private const val STYLE_BUDGET_NS = 5_000_000L
        private const val STYLE_SLICE = 200

        fun lineStart(s: CharSequence, offset: Int): Int =
            if (offset <= 0) 0 else TextUtils.lastIndexOf(s, '\n', offset - 1) + 1

        fun lineEnd(s: CharSequence, start: Int): Int =
            TextUtils.indexOf(s, '\n', start).let { if (it < 0) s.length else it }
    }
}

/** A live-preview span's identity for diffing: what it is and where. */
private data class SpanKey(val what: Any, val a: Int, val b: Int)

/** What a span draws: its class, plus the parameter for those that have one. */
private fun keyOf(o: Any): Any = when (o) {
    is HeadingSpan -> o.javaClass to o.level
    is TaskMark -> o.javaClass to o.done
    is CheckboxSpan -> o.javaClass to o.done
    is BlockMark -> o.javaClass to o.kind
    is AccentSpan -> o.javaClass to o.hasBg
    is ImageLineSpan -> o.bitmap
    is TableRowSpan -> Triple(o.javaClass, o.geometry, o.row)
    else -> o.javaClass
}

