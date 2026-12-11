package io.github.michaelmassoni.jotdown.editor

import android.text.Spanned
import uniffi.jotdown_ffi.TableOp
import uniffi.jotdown_ffi.editTable
import uniffi.jotdown_ffi.tableSourceCells

/** A cell of a drawn table: where the table's first line starts, its row (0 the header) and column. */
data class CellRef(val table: Int, val row: Int, val col: Int)

/**
 * Editing drawn tables without showing their markdown (Linux:
 * `editor/table_edit.rs`): a tapped cell is edited in the cell bar, and a
 * long press opens the row and column menu. Every change rewrites the
 * table's markdown aligned (`core::table`, through `ffi::edit_table`) as one
 * replace, so undo, live preview and autosave see it like typing.
 */
class TableEditor(private val edit: NoteEditText) {
    /** The table whose first line starts at [table]: its markdown range (whole lines), or null. */
    fun range(table: Int): IntRange? {
        val text = edit.text ?: return null
        if (table !in 0 until text.length) return null
        val m = text.getSpans(table, table + 1, BlockMark::class.java).firstOrNull {
            it.kind == BlockMark.Kind.Table && text.getSpanStart(it) <= table && text.getSpanEnd(it) > table
        } ?: return null
        val a = Restyler.lineStart(text, text.getSpanStart(m))
        if (a != table) return null
        return a until Restyler.lineEnd(text, Restyler.lineStart(text, text.getSpanEnd(m) - 1))
    }

    private fun source(r: IntRange) = edit.text!!.substring(r.first, r.last + 1)

    /** The table's cells as markdown source, or null if it's gone. */
    fun cells(table: Int): List<List<String>>? = range(table)?.let { tableSourceCells(source(it)) }

    /** Where row [row]'s line starts (the delimiter line is skipped). */
    fun rowStart(c: CellRef): Int? {
        val text = edit.text ?: return null
        val r = range(c.table) ?: return null
        var at = r.first
        repeat(if (c.row == 0) 0 else c.row + 1) {
            at = Restyler.lineEnd(text, at) + 1
            if (at > r.last) return null
        }
        return at
    }

    /** Applies [op] to the table at [table]; false when nothing changed. */
    fun apply(table: Int, op: TableOp): Boolean {
        val e = edit.text ?: return false
        val r = range(table) ?: return false
        val new = editTable(source(r), op) ?: return false
        e.replace(r.first, r.last + 1, new)
        // Restyle now, so the new geometry is there for the next cell.
        edit.restyler?.restylePending()
        edit.invalidate()
        return true
    }

    /** Saves [text] into cell [c]. */
    fun commit(c: CellRef, text: String) {
        apply(c.table, TableOp.SetCell(c.row.toUInt(), c.col.toUInt(), text))
    }

    /** Shows cell [c] as the one being edited; returns its markdown, or null if it's gone. */
    fun open(c: CellRef?): String? {
        val text = c?.let { cells(it.table)?.getOrNull(it.row)?.getOrNull(it.col) }
        edit.activeCell = if (text != null) c else null
        edit.invalidate()
        if (c != null && text != null) edit.showRow(rowStart(c))
        return text
    }

    /**
     * The cell after (or before) [c], as Tab and Shift+Tab move on Linux:
     * along the row, then on to the next; past the last cell a new row is added.
     */
    fun step(c: CellRef, forward: Boolean): CellRef? {
        val cells = cells(c.table) ?: return null
        val rows = cells.size
        val cols = cells.firstOrNull()?.size ?: return null
        return when {
            forward && c.col + 1 < cols -> c.copy(col = c.col + 1)
            forward && c.row + 1 < rows -> c.copy(row = c.row + 1, col = 0)
            forward -> if (apply(c.table, TableOp.InsertRow(rows.toUInt()))) c.copy(row = rows, col = 0) else null
            c.col > 0 -> c.copy(col = c.col - 1)
            c.row > 0 -> c.copy(row = c.row - 1, col = cols - 1)
            else -> c
        }
    }

    /** Puts the cursor at the end of row [c]'s markdown, which then shows as text. */
    fun editAsMarkdown(c: CellRef) {
        val text = edit.text ?: return
        val at = rowStart(c) ?: return
        edit.activeCell = null
        edit.requestFocus()
        edit.setSelection(Restyler.lineEnd(text, at))
    }

    companion object {
        /** The table cell drawn under ([x], [y]) in [edit]'s view coordinates; see [TableHit]. */
        fun hitAt(edit: NoteEditText, x: Float, y: Float): TableHit? {
            val layout = edit.layout ?: return null
            val text: Spanned = edit.text ?: return null
            val ly = (y - edit.totalPaddingTop + edit.scrollY).toInt()
            val line = layout.getLineForVertical(ly)
            if (ly < layout.getLineTop(line) || ly > layout.getLineBottom(line)) return null
            val a = layout.getLineStart(line)
            val tr = text.getSpans(a, layout.getLineEnd(line), TableRowSpan::class.java)
                .firstOrNull { text.getSpanStart(it) <= a && text.getSpanEnd(it) >= a } ?: return null
            val mark = text.getSpans(a, a + 1, BlockMark::class.java)
                .firstOrNull { it.kind == BlockMark.Kind.Table } ?: return TableHit(null)
            val table = Restyler.lineStart(text, text.getSpanStart(mark))
            if (tr.row < 0) return TableHit(null)
            val lx = x - edit.totalPaddingLeft + edit.scrollX
            var left = 0f
            for ((c, w) in tr.geometry.colWidths.withIndex()) {
                if (lx >= left && lx < left + w) return TableHit(CellRef(table, tr.row, c))
                left += w
            }
            return TableHit(null)
        }
    }
}

/** A touch on a drawn table: [cell] is null between cells (the delimiter line, beside the table). */
class TableHit(val cell: CellRef?)
