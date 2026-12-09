package io.github.michaelmassoni.jotdown

import android.os.Bundle
import android.os.SystemClock
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import uniffi.jotdown_ffi.analyze
import uniffi.jotdown_ffi.coreVersion

private const val SAMPLE = "# Jotdown 😀\n\n**Bold**, *italic* and `code`.\n\n- [ ] a task\n"

/** Milestone 1: proves the Rust core loads and answers. */
class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        val t0 = SystemClock.elapsedRealtimeNanos()
        val spans = analyze(SAMPLE)
        val firstUs = (SystemClock.elapsedRealtimeNanos() - t0) / 1000
        val t1 = SystemClock.elapsedRealtimeNanos()
        analyze(SAMPLE)
        val againUs = (SystemClock.elapsedRealtimeNanos() - t1) / 1000
        setContent {
            val ctx = LocalContext.current
            val scheme = if (isSystemInDarkTheme()) dynamicDarkColorScheme(ctx) else dynamicLightColorScheme(ctx)
            MaterialTheme(colorScheme = scheme) {
                Surface(Modifier.fillMaxSize()) {
                    Column(Modifier.safeDrawingPadding().padding(24.dp)) {
                        Text("Jotdown core ${coreVersion()}", style = MaterialTheme.typography.headlineSmall)
                        Text("${spans.size} spans: first call $firstUs µs (loads the library), then $againUs µs")
                        spans.forEach { Text("${it.start}..${it.end} ${it.style.toString().substringAfter('$').substringBefore('@')}") }
                    }
                }
            }
        }
    }
}
