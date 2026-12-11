package io.github.michaelmassoni.jotdown.editor

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.view.MotionEvent
import android.widget.EditText

/**
 * The note editor's text field: tells the [Restyler] when the cursor moves,
 * and turns taps on drawn checkboxes into ticks instead of cursor moves.
 */
@SuppressLint("AppCompatCustomView")
class NoteEditText(context: Context) : EditText(context) {
    var restyler: Restyler? = null

    /** A quick tap on a rendered link (not one the cursor is in): its raw markdown. */
    var onLinkTap: ((String) -> Unit)? = null

    /** The cursor moved or the text changed (for `[[` suggestions). */
    var onCursor: (() -> Unit)? = null
    private var downX = 0f
    private var downY = 0f
    private var downAt = 0L

    /** A tap on a drawn table: the cell, or null between cells. */
    var onTableTap: ((CellRef?) -> Unit)? = null

    /** A long press on a drawn table cell, at ([x], [y]) in view coordinates: the row and column menu. */
    var onTableMenu: ((CellRef, Float, Float) -> Unit)? = null

    /** The drawn table cell being edited (outlined), or null. */
    var activeCell: CellRef? = null

    init {
        // See NoteEditable: stops a full-note reflow on every keystroke.
        setEditableFactory(NoteEditable.Factory)
        // Handled here, TextView doesn't start a text selection (and drops the release).
        setOnLongClickListener {
            val cell = TableEditor.hitAt(this, downX, downY)?.cell
            val menu = onTableMenu
            if (cell != null && menu != null) {
                menu(cell, downX, downY)
                true
            } else {
                false
            }
        }
    }

    private fun cancelTouch(event: MotionEvent) {
        val cancel = MotionEvent.obtain(event).apply { action = MotionEvent.ACTION_CANCEL }
        super.onTouchEvent(cancel)
        cancel.recycle()
    }

    /** Scrolls so the table row whose line starts at [offset] shows (above the keyboard). */
    fun showRow(offset: Int?) {
        shownRow = offset
        if (offset != null) post { bringPointIntoView(offset) }
    }
    private var shownRow: Int? = null

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        // The keyboard opened for the cell bar: keep the edited row in view.
        if (activeCell != null) shownRow?.let { showRow(it) }
    }
    private var pressed: Pair<Int, Boolean>? = null

    override fun onSelectionChanged(selStart: Int, selEnd: Int) {
        super.onSelectionChanged(selStart, selEnd)
        restyler?.onSelectionChanged()
        onCursor?.invoke()
    }

    /** The checkbox under ([x], [y]) in view coordinates: its start offset and state. */
    private fun checkboxAt(x: Float, y: Float): Pair<Int, Boolean>? {
        val layout = layout ?: return null
        val text = text ?: return null
        val lx = x - totalPaddingLeft + scrollX
        val ly = (y - totalPaddingTop + scrollY).toInt()
        val line = layout.getLineForVertical(ly)
        if (ly < layout.getLineTop(line) || ly > layout.getLineBottom(line)) return null
        val a = layout.getLineStart(line)
        val b = layout.getLineEnd(line)
        for (cb in text.getSpans(a, b, CheckboxSpan::class.java)) {
            val start = text.getSpanStart(cb)
            val left = layout.getPrimaryHorizontal(start)
            val width = paint.textSize * CheckboxSpan.CHECKBOX_EMS
            val slop = paint.textSize * 0.4f
            if (lx >= left - slop && lx <= left + width + slop) return start to cb.done
        }
        return null
    }

    /** The link under a quick tap, unless the cursor is in it: its raw text. */
    private fun linkAt(x: Float, y: Float): String? {
        val layout = layout ?: return null
        val text = text ?: return null
        val ly = (y - totalPaddingTop + scrollY).toInt()
        val line = layout.getLineForVertical(ly)
        if (ly < layout.getLineTop(line) || ly > layout.getLineBottom(line)) return null
        val lx = x - totalPaddingLeft + scrollX
        if (lx < layout.getLineLeft(line) || lx > layout.getLineRight(line)) return null
        val off = layout.getOffsetForHorizontal(line, lx)
        val span = text.getSpans(off, off, LinkSpan::class.java).firstOrNull() ?: return null
        val a = text.getSpanStart(span)
        if (restyler?.linkRevealed(a, text.getSpanEnd(span)) == true) return null
        return text.subSequence(a, text.getSpanEnd(span)).toString()
    }

    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(event: MotionEvent): Boolean {
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                downX = event.x
                downY = event.y
                downAt = event.eventTime
                pressed = checkboxAt(event.x, event.y)
                if (pressed != null) return true
            }
            MotionEvent.ACTION_UP -> {
                pressed?.let { p ->
                    pressed = null
                    if (checkboxAt(event.x, event.y)?.first == p.first) {
                        restyler?.toggleTask(p.first, p.second)
                        performClick()
                    }
                    return true
                }
                // A quick tap on a rendered link opens it; a long press, a drag, or a
                // tap on a link the cursor is in edits as usual.
                val slop = android.view.ViewConfiguration.get(context).scaledTouchSlop
                val quick = event.eventTime - downAt < android.view.ViewConfiguration.getLongPressTimeout()
                val still = kotlin.math.abs(event.x - downX) < slop && kotlin.math.abs(event.y - downY) < slop
                // A quick tap on a drawn table edits the cell instead of moving the
                // cursor into the table's markdown.
                if (quick && still) TableEditor.hitAt(this, downX, downY)?.let { hit ->
                    cancelTouch(event)
                    onTableTap?.invoke(hit.cell)
                    return true
                }
                val tap = onLinkTap
                if (tap != null && quick && still) {
                    linkAt(event.x, event.y)?.let { raw ->
                        val cancel = MotionEvent.obtain(event).apply { action = MotionEvent.ACTION_CANCEL }
                        super.onTouchEvent(cancel)
                        cancel.recycle()
                        tap(raw)
                        return true
                    }
                }
            }
            MotionEvent.ACTION_CANCEL -> if (pressed != null) {
                pressed = null
                return true
            }
            MotionEvent.ACTION_MOVE -> if (pressed != null) return true
        }
        return super.onTouchEvent(event)
    }

    override fun performClick(): Boolean = super.performClick()

    /**
     * Paints checkboxes, bullets and rules over the visible lines, into the
     * room their (transparent) markdown reserves. Spans stay plain metric
     * spans, so Android only redraws what changed (see MdSpans.kt).
     */
    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        val r = restyler ?: return
        val layout = layout ?: return
        val text = text ?: return
        val p = r.palette
        val first = layout.getLineForVertical(maxOf(0, scrollY - totalPaddingTop))
        val last = layout.getLineForVertical(scrollY + height)
        val a = layout.getLineStart(first)
        val b = layout.getLineEnd(last)
        val size = paint.textSize
        val d = p.density
        canvas.save()
        canvas.translate(totalPaddingLeft.toFloat(), totalPaddingTop.toFloat())
        fun centreY(offset: Int): Float {
            val line = layout.getLineForOffset(offset)
            val fm = paint.fontMetrics
            return layout.getLineBaseline(line) + (fm.ascent + fm.descent) / 2
        }
        for (cb in text.getSpans(a, b, CheckboxSpan::class.java)) {
            val start = text.getSpanStart(cb)
            val x = layout.getPrimaryHorizontal(start) + size * 0.1f
            val cy = centreY(start)
            val s = size * 0.95f
            box.set(x, cy - s / 2, x + s, cy + s / 2)
            if (cb.done) {
                draw.style = Paint.Style.FILL
                draw.color = p.accent
                canvas.drawRoundRect(box, 3 * d, 3 * d, draw)
                draw.style = Paint.Style.STROKE
                draw.strokeWidth = 2 * d
                draw.strokeCap = Paint.Cap.ROUND
                draw.color = p.onAccent
                canvas.drawLine(box.left + s * 0.22f, box.centerY(), box.left + s * 0.42f, box.bottom - s * 0.25f, draw)
                canvas.drawLine(box.left + s * 0.42f, box.bottom - s * 0.25f, box.right - s * 0.2f, box.top + s * 0.25f, draw)
            } else {
                draw.style = Paint.Style.STROKE
                draw.strokeWidth = 1.6f * d
                draw.color = p.muted
                canvas.drawRoundRect(box, 3 * d, 3 * d, draw)
            }
        }
        draw.style = Paint.Style.FILL
        draw.color = p.muted
        for (bl in text.getSpans(a, b, BulletSpan::class.java)) {
            val start = text.getSpanStart(bl)
            canvas.drawCircle(layout.getPrimaryHorizontal(start) + size * 0.3f, centreY(start), size * 0.14f, draw)
        }
        val activeRow = activeCell?.let { tables.rowStart(it) }
        for (tr in text.getSpans(a, b, TableRowSpan::class.java)) {
            val start = text.getSpanStart(tr)
            val line = layout.getLineForOffset(start)
            val top = layout.getLineTop(line).toFloat()
            tr.geometry.drawRow(canvas, tr.row, top)
            val cell = activeCell
            if (cell != null && start == activeRow && tr.row >= 0) {
                val w = tr.geometry.colWidths
                val left = (0 until cell.col.coerceAtMost(w.size)).sumOf { w[it] }.toFloat()
                val right = left + w.getOrElse(cell.col) { 0 }
                outline.color = p.accent
                outline.strokeWidth = 2 * d
                box.set(left + d, top + d, right - d, top + tr.height - d)
                canvas.drawRect(box, outline)
            }
        }
        for (im in text.getSpans(a, b, ImageLineSpan::class.java)) {
            val line = layout.getLineForOffset(text.getSpanStart(im))
            canvas.drawBitmap(im.bitmap, 0f, (layout.getLineTop(line) + im.top).toFloat(), null)
        }
        draw.strokeWidth = 1.5f * d
        for (ru in text.getSpans(a, b, RuleSpan::class.java)) {
            val line = layout.getLineForOffset(text.getSpanStart(ru))
            val y = (layout.getLineTop(line) + layout.getLineBottom(line)) / 2f
            canvas.drawLine(0f, y, layout.width.toFloat(), y, draw)
        }
        canvas.restore()
    }

    private val draw = Paint(Paint.ANTI_ALIAS_FLAG)
    private val box = RectF()
    private val outline = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE }

    /** Edits drawn tables (see [TableEditor]). */
    val tables by lazy { TableEditor(this) }
}
