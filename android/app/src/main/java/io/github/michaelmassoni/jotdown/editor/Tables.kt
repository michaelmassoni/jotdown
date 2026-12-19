package io.github.michaelmassoni.jotdown.editor

import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Typeface
import android.text.Layout
import android.text.StaticLayout
import android.text.TextPaint
import android.util.LruCache
import kotlin.math.ceil
import uniffi.jotdown_ffi.TableData
import uniffi.jotdown_ffi.parseTable

/**
 * A markdown table laid out for drawing: column widths that fit the text
 * width (cells wrap when they must), each row's height, and the cells as
 * StaticLayouts. NoteEditText.onDraw paints it row by row into the room the
 * rows' [TableRowSpan]s make, while the table's markdown is shrunk away
 * (Linux: `table_render.rs`).
 */
class TableGeometry private constructor(data: TableData, width: Int, base: TextPaint, palette: Palette) {
    private val d = palette.density
    // Whole pixels, so a column sized as text + 2 * pad gives the text exactly its width.
    private val pad = (6 * d).toInt().toFloat()
    private val line = palette.quoteBar
    private val headerBg = palette.codeBg
    private val cols = data.aligns.size.coerceAtLeast(1)
    val colWidths = IntArray(cols)
    private val cells: List<List<StaticLayout>>
    val rowHeights: IntArray

    init {
        val body = TextPaint(base).apply { color = palette.text }
        val head = TextPaint(body).apply { typeface = Typeface.create(base.typeface, Typeface.BOLD) }
        fun paintFor(r: Int) = if (r == 0) head else body
        // Measure as StaticLayout does and round up, so a column sized to its
        // text never wraps it (truncating here broke "Bed" into "Be/d").
        fun measure(text: CharSequence, r: Int) = ceil(StaticLayout.getDesiredWidth(text, paintFor(r))).toInt()
        val pads = 2 * pad.toInt()
        val natural = IntArray(cols) { c ->
            // At least 32 dp, so an empty column can still be tapped to edit.
            maxOf(data.rows.withIndex().maxOf { (r, row) -> measure(row.getOrElse(c) { "" }, r) } + pads, (32 * d).toInt())
        }
        val longestWord = IntArray(cols) { c ->
            data.rows.withIndex().maxOf { (r, row) ->
                row.getOrElse(c) { "" }.split(' ', '\t').maxOf { measure(it, r) }
            } + pads
        }
        fitColumns(natural, longestWord, width - 1, (40 * d).toInt()).copyInto(colWidths)
        cells = data.rows.mapIndexed { r, row ->
            (0 until cols).map { c ->
                val text = row.getOrElse(c) { "" }
                val align = when (data.aligns.getOrElse(c) { 0 }.toInt()) {
                    1 -> Layout.Alignment.ALIGN_CENTER
                    2 -> Layout.Alignment.ALIGN_OPPOSITE
                    else -> Layout.Alignment.ALIGN_NORMAL
                }
                StaticLayout.Builder.obtain(text, 0, text.length, paintFor(r), (colWidths[c] - 2 * pad).toInt().coerceAtLeast(1))
                    .setAlignment(align)
                    .setIncludePad(false)
                    .build()
            }
        }
        rowHeights = IntArray(cells.size) { r -> cells[r].maxOf { it.height } + (2 * pad).toInt() }
    }

    /** The thin gap drawn for the delimiter row (`|---|`). */
    val gap = (2 * d).toInt()

    private val stroke = Paint().apply { strokeWidth = maxOf(1f, d) }

    /** Paints row [r] (or the delimiter row when -1) with its top at [top]. */
    fun drawRow(canvas: Canvas, r: Int, top: Float) {
        if (r < 0) return
        val h = rowHeights[r].toFloat()
        val w = colWidths.sum().toFloat()
        if (r == 0) {
            stroke.color = headerBg
            stroke.style = Paint.Style.FILL
            canvas.drawRect(0f, top, w, top + h, stroke)
        }
        stroke.style = Paint.Style.STROKE
        stroke.color = line
        if (r == 0) canvas.drawLine(0f, top, w, top, stroke)
        canvas.drawLine(0f, top + h, w, top + h, stroke)
        var x = 0f
        canvas.drawLine(0f, top, 0f, top + h, stroke)
        for ((c, cw) in colWidths.withIndex()) {
            canvas.save()
            canvas.translate(x + pad, top + pad)
            cells[r][c].draw(canvas)
            canvas.restore()
            x += cw
            canvas.drawLine(x, top, x, top + h, stroke)
        }
    }

    companion object {
        private val parsed = LruCache<String, TableData>(64)
        private val laidOut = LruCache<String, TableGeometry>(32)

        /** The geometry of the table with markdown [source], [width] px wide (cached). */
        fun of(source: String, width: Int, paint: TextPaint, palette: Palette): TableGeometry? {
            val key = "$width|${paint.textSize}|${palette.hashCode()}|$source"
            laidOut.get(key)?.let { return it }
            val data = parsed.get(source) ?: (parseTable(source) ?: return null).also { parsed.put(source, it) }
            if (data.rows.isEmpty()) return null
            return TableGeometry(data, width, paint, palette).also { laidOut.put(key, it) }
        }
    }
}

/**
 * Makes one table row's line exactly as tall as the drawn row ([row] -1 is
 * the delimiter row). The line spacing multiplier is applied after this, so
 * the height is divided by it.
 */
class TableRowSpan(val geometry: TableGeometry, val row: Int, private val spacing: Float) :
    android.text.style.LineHeightSpan, Drawn {
    val height get() = if (row < 0) geometry.gap else geometry.rowHeights[row]

    override fun chooseHeight(text: CharSequence?, start: Int, end: Int, spanstartv: Int, lineHeight: Int, fm: Paint.FontMetricsInt) {
        val h = (height / spacing).toInt().coerceAtLeast(1)
        fm.top = -h
        fm.ascent = -h
        fm.descent = 0
        fm.bottom = 0
    }
}
