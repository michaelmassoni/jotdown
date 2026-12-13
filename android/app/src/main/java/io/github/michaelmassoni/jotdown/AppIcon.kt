package io.github.michaelmassoni.jotdown

import android.content.ComponentName
import android.content.Context
import android.content.pm.PackageManager
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Palette
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.colorResource
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.dp

/**
 * The launcher icon: light or dark background. Each is an activity-alias in the manifest; the
 * chosen one is enabled and the other disabled, so PackageManager itself remembers the choice.
 */
object AppIcon {
    private const val LIGHT = ".IconLight"
    private const val DARK = ".IconDark"

    private fun component(ctx: Context, alias: String) =
        ComponentName(ctx.packageName, "io.github.michaelmassoni.jotdown$alias")

    fun isDark(ctx: Context): Boolean =
        ctx.packageManager.getComponentEnabledSetting(component(ctx, DARK)) ==
            PackageManager.COMPONENT_ENABLED_STATE_ENABLED

    fun setDark(ctx: Context, dark: Boolean) {
        if (dark == isDark(ctx)) return
        val pm = ctx.packageManager
        // Enable the new entry before disabling the old, so there is always one launcher icon.
        val (on, off) = if (dark) DARK to LIGHT else LIGHT to DARK
        pm.setComponentEnabledSetting(
            component(ctx, on), PackageManager.COMPONENT_ENABLED_STATE_ENABLED, PackageManager.DONT_KILL_APP,
        )
        pm.setComponentEnabledSetting(
            component(ctx, off), PackageManager.COMPONENT_ENABLED_STATE_DISABLED, PackageManager.DONT_KILL_APP,
        )
    }
}

@Composable
fun AppIconDialog(onDismiss: () -> Unit) {
    val ctx = LocalContext.current
    var dark by remember { mutableStateOf(AppIcon.isDark(ctx)) }
    AlertDialog(
        onDismissRequest = onDismiss,
        icon = { Icon(Icons.Outlined.Palette, null) },
        title = { Text("App icon") },
        text = {
            Column {
                Text(
                    "Your launcher may take a moment to show the change.",
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    style = MaterialTheme.typography.bodyMedium,
                )
                Row(
                    Modifier.fillMaxWidth().padding(top = 20.dp),
                    horizontalArrangement = Arrangement.SpaceEvenly,
                ) {
                    for ((isDark, label) in listOf(false to "Light", true to "Dark")) {
                        IconChoice(
                            label = label,
                            background = colorResource(
                                if (isDark) R.color.ic_launcher_background_dark else R.color.ic_launcher_background,
                            ),
                            selected = dark == isDark,
                        ) {
                            dark = isDark
                            AppIcon.setDark(ctx, isDark)
                        }
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text("Done") } },
    )
}

@Composable
private fun IconChoice(label: String, background: Color, selected: Boolean, onClick: () -> Unit) {
    val ring = if (selected) MaterialTheme.colorScheme.primary else Color.Transparent
    Column(
        Modifier.clip(RoundedCornerShape(16.dp)).clickable(onClick = onClick).padding(8.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box(
            Modifier.border(3.dp, ring, CircleShape).padding(6.dp).size(72.dp).clip(CircleShape).background(background),
            contentAlignment = Alignment.Center,
        ) {
            // The foreground is drawn on a 108 dp canvas, of which a launcher shows the middle 72.
            Image(painterResource(R.mipmap.ic_launcher_foreground), null, Modifier.requiredSize(108.dp))
        }
        Text(
            label,
            Modifier.padding(top = 8.dp),
            style = MaterialTheme.typography.labelLarge,
            color = if (selected) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface,
        )
    }
}
