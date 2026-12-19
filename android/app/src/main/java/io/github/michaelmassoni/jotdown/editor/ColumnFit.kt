package io.github.michaelmassoni.jotdown.editor

/**
 * Column widths for a drawn table, like HTML's auto layout: columns that fit
 * keep their [natural] width (the table may be narrower than [width]); when
 * they don't all fit, the narrow ones keep theirs and the wide ones share
 * what's left, so the table fills [width].
 *
 * A wrapping column stays at least [minContent] wide (its longest word), so
 * short words don't break mid-word. If all the longest words together don't
 * fit, each column is only promised an equal share of [width]. A column also
 * stays at least [floor] wide when its natural width is larger. All widths
 * include the cell padding.
 */
internal fun fitColumns(natural: IntArray, minContent: IntArray, width: Int, floor: Int): IntArray {
    val cols = natural.size
    val out = IntArray(cols)
    if (cols == 0) return out
    fun mins(cap: Int) = IntArray(cols) { c ->
        minOf(natural[c], maxOf(minOf(minContent[c], cap), minOf(floor, natural[c])))
    }
    val min = mins(width).takeIf { it.sum() <= width } ?: mins(width / cols)
    var left = width
    var minsLeft = min.sum()
    var colsLeft = cols
    for (c in (0 until cols).sortedBy { natural[it] }) {
        minsLeft -= min[c]
        // An equal share of what's left, but leave the later columns their minimums.
        val share = minOf(left / colsLeft, left - minsLeft)
        out[c] = minOf(natural[c], maxOf(min[c], share))
        left -= out[c]
        colsLeft--
    }
    return out
}
