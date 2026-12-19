package io.github.michaelmassoni.jotdown.editor

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Test

class ColumnFitTest {
    @Test
    fun columnsThatFitKeepTheirNaturalWidth() {
        val natural = intArrayOf(120, 90, 200, 160)
        assertArrayEquals(natural, fitColumns(natural, intArrayOf(120, 90, 150, 160), 1000, 100))
    }

    @Test
    fun wideColumnsShareWhatIsLeftAndFillTheWidth() {
        val out = fitColumns(intArrayOf(80, 60, 900, 700), intArrayOf(80, 60, 200, 150), 1000, 100)
        assertArrayEquals(intArrayOf(80, 60, 430, 430), out)
        assertEquals(1000, out.sum())
    }

    @Test
    fun aWrappingColumnKeepsItsLongestWordWhole() {
        // An equal share (333) would break column 2's 450-px word.
        val out = fitColumns(intArrayOf(600, 600, 600), intArrayOf(100, 100, 450), 1000, 100)
        assertEquals(450, out[2])
        assertEquals(1000, out.sum())
    }

    @Test
    fun whenTheLongestWordsDontFitEachColumnGetsAnEqualShare() {
        val out = fitColumns(intArrayOf(900, 900), intArrayOf(600, 800), 1000, 100)
        assertEquals(1000, out.sum())
        assertEquals(500, out[1])
    }

    @Test
    fun emptyTable() {
        assertArrayEquals(IntArray(0), fitColumns(IntArray(0), IntArray(0), 1000, 100))
    }
}
