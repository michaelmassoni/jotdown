package io.github.michaelmassoni.jotdown.editor

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.FormatIndentDecrease
import androidx.compose.material.icons.automirrored.filled.FormatIndentIncrease
import androidx.compose.material.icons.automirrored.filled.FormatListBulleted
import androidx.compose.material.icons.automirrored.filled.Redo
import androidx.compose.material.icons.automirrored.filled.Undo
import androidx.compose.material.icons.filled.Checklist
import androidx.compose.material.icons.filled.Code
import androidx.compose.material.icons.filled.FormatBold
import androidx.compose.material.icons.filled.FormatItalic
import androidx.compose.material.icons.filled.FormatListNumbered
import androidx.compose.material.icons.filled.FormatQuote
import androidx.compose.material.icons.filled.FormatStrikethrough
import androidx.compose.material.icons.filled.Image
import androidx.compose.material.icons.filled.Link
import androidx.compose.material.icons.filled.Title
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.unit.dp
import uniffi.jotdown_ffi.FormatCommand
import uniffi.jotdown_ffi.formatText

/**
 * Formatting buttons shown just above the keyboard while it's open. The
 * edits come from core (`core/src/format.rs`, same behaviour as the Linux
 * selection format bar); applying them through the Editable keeps undo,
 * live preview and autosave working as for typing.
 */
@Composable
fun FormatBar(edit: NoteEditText?, onImage: () -> Unit) {
    fun run(cmd: FormatCommand) {
        val e = edit?.text ?: return
        val c = formatText(e.toString(), edit.selectionStart.toUInt(), edit.selectionEnd.toUInt(), cmd)
        e.replace(c.start.toInt(), c.end.toInt(), c.insert)
        edit.setSelection(c.selStart.toInt().coerceIn(0, e.length), c.selEnd.toInt().coerceIn(0, e.length))
    }

    Surface(color = MaterialTheme.colorScheme.surfaceContainer) {
        HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
        Row(
            Modifier.fillMaxWidth().height(48.dp).horizontalScroll(rememberScrollState()),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Button(Icons.AutoMirrored.Filled.Undo, "Undo") { edit?.onTextContextMenuItem(android.R.id.undo) }
            Button(Icons.AutoMirrored.Filled.Redo, "Redo") { edit?.onTextContextMenuItem(android.R.id.redo) }
            Separator()
            Button(Icons.Filled.FormatBold, "Bold") { run(FormatCommand.BOLD) }
            Button(Icons.Filled.FormatItalic, "Italic") { run(FormatCommand.ITALIC) }
            Button(Icons.Filled.FormatStrikethrough, "Strikethrough") { run(FormatCommand.STRIKE) }
            Button(Icons.Filled.Code, "Code") { run(FormatCommand.CODE) }
            Button(Icons.Filled.Link, "Link") { run(FormatCommand.LINK) }
            Button(Icons.Filled.Image, "Insert image", onImage)
            Separator()
            Button(Icons.Filled.Title, "Heading") { run(FormatCommand.HEADING) }
            Button(Icons.Filled.FormatQuote, "Quote") { run(FormatCommand.QUOTE) }
            Button(Icons.AutoMirrored.Filled.FormatListBulleted, "Bulleted list") { run(FormatCommand.BULLET) }
            Button(Icons.Filled.Checklist, "Task list") { run(FormatCommand.TASK) }
            Button(Icons.Filled.FormatListNumbered, "Numbered list") { run(FormatCommand.NUMBERED) }
            Button(Icons.AutoMirrored.Filled.FormatIndentIncrease, "Indent") { run(FormatCommand.INDENT) }
            Button(Icons.AutoMirrored.Filled.FormatIndentDecrease, "Outdent") { run(FormatCommand.OUTDENT) }
        }
    }
}

@Composable
private fun Button(icon: ImageVector, label: String, onClick: () -> Unit) {
    IconButton(onClick = onClick) { Icon(icon, label) }
}

@Composable
private fun Separator() {
    VerticalDivider(Modifier.height(24.dp).width(1.dp), color = MaterialTheme.colorScheme.outlineVariant)
}
