package io.github.michaelmassoni.jotdown.editor

import android.text.Spannable
import android.text.SpannableStringBuilder
import android.widget.EditText
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import kotlin.random.Random

/**
 * Incremental restyle must give exactly the spans a full restyle gives
 * (the Android twin of Linux's `incremental_restyle_matches_full`).
 * Runs on a device or emulator: `gradle connectedDebugAndroidTest`.
 */
@RunWith(AndroidJUnit4::class)
class RestyleTest {
    private val palette = Palette(1, 2, 3, 4, 5, 6, 1f)

    private val pieces = listOf(
        "\n", "\n\n", "text ", "more words ", "**", "*", "`", "~~", "# ", "## ", "> ", "- ", "- [ ] ", "- [x] ",
        "1. ", "```\n", "```rust\n", "---\n", "| a | b |\n", "|---|---|\n", "[l](x.md) ", "![i](p.png)", "  ",
        "tags: [a, b]\n", "    indented\n",
    )

    private fun describe(text: Spannable): List<String> = text.getSpans(0, text.length, MdSpan::class.java).map { sp ->
        val extra = when (sp) {
            is HeadingSpan -> "${sp.level}"
            is TaskMark -> "${sp.done}"
            is CheckboxSpan -> "${sp.done}"
            is BlockMark -> sp.kind.name
            else -> ""
        }
        "${sp.javaClass.simpleName}$extra ${text.getSpanStart(sp)}..${text.getSpanEnd(sp)}"
    }.sorted()

    @Test
    fun incrementalMatchesFull() {
        val inst = InstrumentationRegistry.getInstrumentation()
        inst.runOnMainSync {
            val ctx = inst.targetContext
            for (seed in 0 until 100) {
                val rnd = Random(seed)
                // NoteEditText: covers NoteEditable (its watcher wrapping and batching) too.
                val edit = NoteEditText(ctx)
                val r = Restyler(edit, palette) { false }
                val start = buildString { repeat(rnd.nextInt(5, 30)) { append(pieces.random(rnd)) } }
                edit.setText(start)
                r.restyleRange(edit.text, 0, edit.text.length)
                edit.addTextChangedListener(r.watcher)
                repeat(60) { step ->
                    val e = edit.text
                    val before = e.toString()
                    var what: String
                    if (e.isNotEmpty() && rnd.nextInt(3) == 0) {
                        val a = rnd.nextInt(e.length)
                        val b = (a + rnd.nextInt(1, 8)).coerceAtMost(e.length)
                        what = "delete $a..$b"
                        e.delete(a, b)
                    } else {
                        val at = rnd.nextInt(e.length + 1)
                        val p = pieces.random(rnd)
                        what = "insert ${p.replace("\n", "⏎")} at $at"
                        e.insert(at, p)
                    }
                    r.restylePending()
                    val full = SpannableStringBuilder(e.toString())
                    Restyler(EditText(ctx), palette) { false }.restyleRange(full, 0, full.length)
                    assertEquals("seed $seed step $step $what region ${r.lastRegion} len ${e.length}\nbefore:\n$before\nafter:\n$e", describe(full), describe(e))
                }
            }
        }
    }
}
