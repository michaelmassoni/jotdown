package io.github.michaelmassoni.jotdown.editor

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.ArrowForward
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp
import uniffi.jotdown_ffi.TableOp

/** "Header, column 2" or "Row 1, column 2". */
fun cellLabel(c: CellRef) = if (c.row == 0) "Header, column ${c.col + 1}" else "Row ${c.row}, column ${c.col + 1}"

/**
 * The cell being edited in a drawn table, just above the keyboard: its text,
 * previous and next cell (next past the last cell adds a row, like Tab on
 * Linux), the row and column menu, and Done. [save] writes [value] into the
 * table; [onMove] gets the cell to edit next (null: close), after saving.
 */
@Composable
fun TableCellBar(
    tables: TableEditor,
    cell: CellRef,
    value: TextFieldValue,
    onValue: (TextFieldValue) -> Unit,
    save: () -> Unit,
    onMove: (CellRef?) -> Unit,
) {
    var menu by remember(cell) { mutableStateOf(false) }
    val focus = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current
    LaunchedEffect(cell) {
        focus.requestFocus()
        keyboard?.show()
    }
    fun step(forward: Boolean) {
        save()
        onMove(tables.step(cell, forward))
    }

    Surface(color = MaterialTheme.colorScheme.surfaceContainer) {
        HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
        Row(Modifier.fillMaxWidth().padding(start = 12.dp, end = 4.dp, top = 6.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            OutlinedTextField(
                value = value,
                onValueChange = onValue,
                modifier = Modifier.weight(1f).focusRequester(focus),
                label = { Text(cellLabel(cell)) },
                singleLine = true,
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Next),
                keyboardActions = KeyboardActions(onNext = { step(true) }),
            )
            IconButton(onClick = { step(false) }) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Previous cell") }
            IconButton(onClick = { step(true) }) { Icon(Icons.AutoMirrored.Filled.ArrowForward, "Next cell") }
            Box {
                IconButton(onClick = { menu = true }) { Icon(Icons.Filled.MoreVert, "Row and column") }
                TableMenu(tables, cell, menu, onDismiss = { menu = false }, before = { save() }, onDone = onMove)
            }
            IconButton(onClick = {
                save()
                onMove(null)
            }) { Icon(Icons.Filled.Check, "Done") }
        }
    }
}

/**
 * The row and column menu for [cell] (as the Linux right-click menu): add,
 * move or delete rows and columns, or edit the row as markdown. [before]
 * runs first (saving the cell bar's text); [onDone] gets the cell to edit
 * afterwards, or null.
 */
@Composable
fun TableMenu(
    tables: TableEditor,
    cell: CellRef,
    expanded: Boolean,
    onDismiss: () -> Unit,
    before: () -> Unit = {},
    onDone: (CellRef?) -> Unit,
    editing: Boolean = true,
) {
    if (!expanded) return
    val cells = tables.cells(cell.table)
    val rows = cells?.size ?: 0
    val cols = cells?.firstOrNull()?.size ?: 0
    val body = cell.row > 0
    // Where the edited cell ends up, so its outline follows it (or none, from a long press).
    fun run(op: TableOp, then: CellRef) {
        onDismiss()
        before()
        val moved = tables.apply(cell.table, op)
        onDone(if (editing) (if (moved) then else cell) else null)
    }
    DropdownMenu(expanded = true, onDismissRequest = onDismiss) {
        Item("Add row above", body) { run(TableOp.InsertRow(cell.row.toUInt()), cell.copy(row = cell.row + 1)) }
        Item("Add row below") { run(TableOp.InsertRow((cell.row + 1).toUInt()), cell) }
        Item("Move row up", cell.row > 1) { run(TableOp.MoveRow(cell.row.toUInt(), (cell.row - 1).toUInt()), cell.copy(row = cell.row - 1)) }
        Item("Move row down", body && cell.row + 1 < rows) { run(TableOp.MoveRow(cell.row.toUInt(), (cell.row + 1).toUInt()), cell.copy(row = cell.row + 1)) }
        Item("Delete row", body) {
            onDismiss()
            before()
            tables.apply(cell.table, TableOp.DeleteRow(cell.row.toUInt()))
            onDone(if (editing) cell.copy(row = (cell.row).coerceAtMost(rows - 2)) else null)
        }
        HorizontalDivider()
        Item("Add column left") { run(TableOp.InsertCol(cell.col.toUInt()), cell.copy(col = cell.col + 1)) }
        Item("Add column right") { run(TableOp.InsertCol((cell.col + 1).toUInt()), cell) }
        Item("Move column left", cell.col > 0) { run(TableOp.MoveCol(cell.col.toUInt(), (cell.col - 1).toUInt()), cell.copy(col = cell.col - 1)) }
        Item("Move column right", cell.col + 1 < cols) { run(TableOp.MoveCol(cell.col.toUInt(), (cell.col + 1).toUInt()), cell.copy(col = cell.col + 1)) }
        Item("Delete column", cols > 1) {
            onDismiss()
            before()
            tables.apply(cell.table, TableOp.DeleteCol(cell.col.toUInt()))
            onDone(if (editing) cell.copy(col = cell.col.coerceAtMost(cols - 2)) else null)
        }
        HorizontalDivider()
        Item("Edit as markdown") {
            onDismiss()
            before()
            onDone(null)
            tables.editAsMarkdown(cell)
        }
    }
}

@Composable
private fun Item(label: String, enabled: Boolean = true, onClick: () -> Unit) {
    DropdownMenuItem(text = { Text(label) }, onClick = onClick, enabled = enabled)
}
