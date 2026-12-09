package io.github.michaelmassoni.jotdown.editor

import android.os.SystemClock
import android.util.Log
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Test
import org.junit.runner.RunWith
import uniffi.jotdown_ffi.analyzeRegion
import uniffi.jotdown_ffi.coreVersion

/**
 * Timing of the calls live preview makes per keystroke. Prints to logcat
 * (tag `jotdown-perf`); it asserts nothing. Run on a device:
 * `gradle connectedDebugAndroidTest -Pandroid.testInstrumentationRunnerArguments.class=io.github.michaelmassoni.jotdown.editor.PerfTest`
 */
@RunWith(AndroidJUnit4::class)
class PerfTest {
    private fun time(label: String, n: Int, f: () -> Unit) {
        repeat(n / 4) { f() } // warm up the JIT
        val t0 = SystemClock.elapsedRealtimeNanos()
        repeat(n) { f() }
        Log.i("jotdown-perf", "$label: ${(SystemClock.elapsedRealtimeNanos() - t0) / n / 1000.0} µs")
    }

    @Test
    fun ffiCalls() {
        val para = "Some **bold**, *italic*, `code`, ~~gone~~ and a [link](other.md) in a paragraph of about a hundred chars."
        time("empty call (coreVersion)", 2000) { coreVersion() }
        time("analyzeRegion, 110-char paragraph", 2000) { analyzeRegion(para, false) }
        val big = (0 until 50).joinToString("\n") { para }
        time("analyzeRegion, 50 paragraphs (5.5 KB)", 200) { analyzeRegion(big, false) }
        time("FastCore.spans, 110-char paragraph", 2000) { FastCore.spans(para, false) }
        time("FastCore.spans, 50 paragraphs (5.5 KB)", 200) { FastCore.spans(big, false) }
    }
}
