package io.github.michaelmassoni.jotdown

import io.github.michaelmassoni.jotdown.editor.TableMenu
import io.github.michaelmassoni.jotdown.editor.TableCellBar
import io.github.michaelmassoni.jotdown.editor.CellRef
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.IntOffset
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.Box
import android.graphics.text.LineBreaker
import android.text.InputType
import android.text.Layout
import android.util.TypedValue
import android.view.Gravity
import io.github.michaelmassoni.jotdown.editor.NoteEditText
import io.github.michaelmassoni.jotdown.editor.Palette
import uniffi.jotdown_ffi.Span
import io.github.michaelmassoni.jotdown.editor.FastCore
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.fillMaxWidth
import io.github.michaelmassoni.jotdown.editor.FormatBar
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.TextButton
import androidx.compose.ui.Alignment
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.coroutines.launch
import android.provider.OpenableColumns
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.saveable.rememberSaveable
import io.github.michaelmassoni.jotdown.editor.Images
import uniffi.jotdown_ffi.attachmentPath
import uniffi.jotdown_ffi.imageMarkdown
import android.content.ActivityNotFoundException
import android.content.Intent
import android.net.Uri
import android.widget.Toast
import androidx.core.content.FileProvider
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.SuggestionChip
import androidx.compose.material3.Surface
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.platform.LocalContext
import uniffi.jotdown_ffi.LinkTarget
import uniffi.jotdown_ffi.NoteIndex
import uniffi.jotdown_ffi.NoteSuggestion
import uniffi.jotdown_ffi.writeNote
import uniffi.jotdown_ffi.VaultException
import uniffi.jotdown_ffi.readNote
import java.io.File

/** Opening a note: read off the main thread, then edit, or explain why not. */
private sealed interface Loaded {
    data object Loading : Loaded
    data class Text(val text: String, val spans: List<Span>) : Loaded
    data class Failed(val message: String) : Loaded
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun EditorScreen(path: String, vault: String, startLine: Int = 0, onClose: () -> Unit, onOpenNote: (String) -> Unit) {
    var loaded by remember(path) { mutableStateOf<Loaded>(Loaded.Loading) }
    var status by remember(path) { mutableStateOf<SaveStatus>(SaveStatus.Saved) }
    var session by remember(path) { mutableStateOf<NoteSession?>(null) }
    var conflict by remember(path) { mutableStateOf(false) }
    var editRef by remember(path) { mutableStateOf<NoteEditText?>(null) }
    // Drawn-table editing: the cell in the cell bar and its text, and a long press's menu.
    var cell by remember(path) { mutableStateOf<CellRef?>(null) }
    var cellValue by remember(path) { mutableStateOf(TextFieldValue("")) }
    var tableMenu by remember(path) { mutableStateOf<Triple<CellRef, Float, Float>?>(null) }
    fun saveCell() {
        cell?.let { editRef?.tables?.commit(it, cellValue.text) }
    }
    /** Edits [next] in the cell bar (null: closes it); the current cell is saved already. */
    fun openCell(next: CellRef?) {
        val t = editRef?.tables?.open(next)
        cell = if (t != null) next else null
        cellValue = TextFieldValue(t ?: "", TextRange((t ?: "").length))
    }
    fun closeCell() {
        saveCell()
        openCell(null)
    }
    val colors = MaterialTheme.colorScheme
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    // Notes of the vault, for links and `[[` suggestions (listed once per open note).
    var index by remember(vault) { mutableStateOf<NoteIndex?>(null) }
    LaunchedEffect(vault) { index = withContext(Dispatchers.IO) { NoteIndex(vault) } }
    var wikiQuery by remember(path) { mutableStateOf<String?>(null) }
    var suggestions by remember(path) { mutableStateOf<List<NoteSuggestion>>(emptyList()) }
    LaunchedEffect(wikiQuery, index) {
        val q = wikiQuery
        val idx = index
        suggestions = if (q == null || idx == null) emptyList() else withContext(Dispatchers.IO) { idx.suggest(q, 6u) }
    }

    /** Replaces the `[[query` before the cursor with the picked note's link. */
    fun pick(s: NoteSuggestion) {
        val e = editRef?.text ?: return
        val cursor = editRef?.selectionEnd ?: return
        val q = wikiQuery ?: return
        val start = cursor - q.length
        // A name shared by two notes needs the path to be unambiguous.
        val name = if (suggestions.count { it.name.equals(s.name, ignoreCase = true) } > 1) s.rel else s.name
        val close = if (e.length >= cursor + 2 && e.substring(cursor, cursor + 2) == "]]") "" else "]]"
        e.replace(start, cursor, name + close)
        editRef?.setSelection((start + name.length + 2).coerceAtMost(e.length))
        wikiQuery = null
    }

    // ---- inserting images: copy into the attachments folder, then embed ----
    var imageMenu by remember { mutableStateOf(false) }
    var cameraTarget by rememberSaveable { mutableStateOf<String?>(null) }

    /** Puts `![](…)` for [image] at the cursor, on a line of its own. */
    fun embed(image: String) {
        val edit = editRef ?: return
        val e = edit.text ?: return
        val at = edit.selectionEnd.coerceIn(0, e.length)
        val md = imageMarkdown(path, image)
        val before = if (at > 0 && e[at - 1] != '\n') "\n" else ""
        val after = if (at < e.length && e[at] != '\n') "\n" else ""
        e.insert(at, before + md + after)
        edit.setSelection((at + before.length + md.length).coerceAtMost(e.length))
        Images.forgetMissing()
    }

    val pickPhoto = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri ->
        uri ?: return@rememberLauncherForActivityResult
        scope.launch {
            val saved = withContext(Dispatchers.IO) {
                try {
                    // The picker's names are media-store numbers ("3137.png"), so name it by
                    // date, like Linux's "Pasted image <time>.png"; keep the file's type.
                    val shown = ctx.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)
                        ?.use { c -> if (c.moveToFirst()) c.getString(0) else null }
                    val ext = shown?.substringAfterLast('.', "")?.takeIf { it.length in 2..5 }
                        ?: android.webkit.MimeTypeMap.getSingleton().getExtensionFromMimeType(ctx.contentResolver.getType(uri))
                        ?: "jpg"
                    val name = "Image ${stamp()}.$ext"
                    val target = attachmentPath(vault, path, name)
                    ctx.contentResolver.openInputStream(uri)?.use { input -> File(target).outputStream().use { input.copyTo(it) } }
                    target
                } catch (e: Exception) {
                    null
                }
            }
            if (saved != null) embed(saved) else Toast.makeText(ctx, "Couldn't add the image", Toast.LENGTH_SHORT).show()
        }
    }
    val takePhoto = rememberLauncherForActivityResult(ActivityResultContracts.TakePicture()) { ok ->
        val target = cameraTarget
        cameraTarget = null
        if (ok && target != null) embed(target) else target?.let { File(it).delete() }
    }

    fun openLink(raw: String) {
        val idx = index ?: return
        scope.launch {
            when (val t = withContext(Dispatchers.IO) { idx.resolveLink(raw, path) }) {
                is LinkTarget.Note -> onOpenNote(t.path)
                is LinkTarget.NewNote -> {
                    val ok = withContext(Dispatchers.IO) {
                        try { File(t.path).parentFile?.mkdirs(); writeNote(t.path, ""); true } catch (_: VaultException) { false }
                    }
                    if (ok) onOpenNote(t.path)
                }
                is LinkTarget.External -> openExternal(ctx, Uri.parse(t.url), null)
                is LinkTarget.File -> openExternal(
                    ctx,
                    FileProvider.getUriForFile(ctx, "${ctx.packageName}.files", File(t.path)),
                    ctx.contentResolver.getType(Uri.fromFile(File(t.path))),
                )
                null -> Toast.makeText(ctx, "Can't open that link", Toast.LENGTH_SHORT).show()
            }
        }
    }

    LaunchedEffect(path) {
        loaded = withContext(Dispatchers.IO) {
            try { readNote(path).let { Loaded.Text(it, NoteSession.spansFor(it)) } } catch (e: VaultException) {
                Loaded.Failed(e.message ?: "couldn't read it")
            }
        }
    }

    // Save when the app goes to the background; look for outside changes on return.
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    DisposableEffect(lifecycle, session) {
        val obs = LifecycleEventObserver { _, event ->
            when (event) {
                Lifecycle.Event.ON_PAUSE -> session?.pause()
                Lifecycle.Event.ON_RESUME -> session?.resume()
                else -> {}
            }
        }
        lifecycle.addObserver(obs)
        onDispose { lifecycle.removeObserver(obs) }
    }
    // Capture: by the time this disposes, `session` may already be the next one.
    DisposableEffect(session) {
        val s = session
        onDispose { s?.stop() }
    }

    // Back closes the table cell bar first (saving the cell).
    BackHandler { if (cell != null) closeCell() else onClose() }

    if (imageMenu) {
        AlertDialog(
            onDismissRequest = { imageMenu = false },
            title = { Text("Insert image") },
            text = { Text("It is saved in the attachments folder and shown in the note.") },
            confirmButton = {
                TextButton(onClick = {
                    imageMenu = false
                    pickPhoto.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly))
                }) { Text("Choose a photo") }
            },
            dismissButton = {
                TextButton(onClick = {
                    imageMenu = false
                    scope.launch {
                        val target = withContext(Dispatchers.IO) { attachmentPath(vault, path, "Photo ${stamp()}.jpg") }
                        cameraTarget = target
                        takePhoto.launch(FileProvider.getUriForFile(ctx, "${ctx.packageName}.files", File(target)))
                    }
                }) { Text("Take a photo") }
            },
        )
    }

    if (conflict) {
        val s = session
        ConflictDialog(
            onMine = { conflict = false; s?.keepMine() },
            onTheirs = { conflict = false; s?.useTheirs() },
            onBoth = { conflict = false; s?.keepBoth() },
        )
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = {
                    Column {
                        Text(File(path).nameWithoutExtension, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        if (loaded is Loaded.Text) {
                            val (label, color) = when (val s = status) {
                                SaveStatus.Saved -> "Saved" to colors.onSurfaceVariant
                                SaveStatus.Edited -> "Edited" to colors.onSurfaceVariant
                                SaveStatus.Conflict -> "Changed on another device" to colors.error
                                is SaveStatus.Error -> "Not saved: ${s.message}" to colors.error
                            }
                            val long = (loaded as Loaded.Text).text.length > NoteSession.LIVE_PREVIEW_MAX
                            val shown = if (long && status !is SaveStatus.Error && status != SaveStatus.Conflict) "$label · long note, shown as plain text" else label
                            Text(shown, style = MaterialTheme.typography.bodySmall, color = color, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        }
                    }
                },
                navigationIcon = {
                    IconButton(onClick = { closeCell(); onClose() }) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") }
                },
            )
        },
    ) { pad ->
        // consumeWindowInsets: the Scaffold padding already includes the navigation bar,
        // which the keyboard inset also covers; without it that height counts twice.
        val mod = Modifier.padding(pad).consumeWindowInsets(pad).imePadding().fillMaxSize()
        when (val l = loaded) {
            Loaded.Loading -> {}
            is Loaded.Failed -> Column(mod.padding(24.dp)) {
                Text("Can't open this note", style = MaterialTheme.typography.titleMedium)
                Text(l.message, color = colors.onSurfaceVariant)
            }
            is Loaded.Text -> Column(mod) {
            Box(Modifier.weight(1f).fillMaxWidth()) {
            AndroidView(
                modifier = Modifier.fillMaxSize(),
                factory = { c ->
                    NoteEditText(c).also { editRef = it }.apply {
                        onLinkTap = { raw -> openLink(raw) }
                        onTableTap = { hit ->
                            if (hit != null) {
                                saveCell()
                                openCell(hit)
                            }
                        }
                        onTableMenu = { hit, x, y -> tableMenu = Triple(hit, x, y) }
                        // Back to the text: the cell bar closes (saving the cell).
                        setOnFocusChangeListener { _, has -> if (has && cell != null) closeCell() }
                        onCursor = { wikiQuery = wikiQueryAt(this) }
                        // Exact size: with WRAP_CONTENT (the default here) every edit makes
                        // TextView re-measure the whole note, which with replacement spans
                        // took up to seconds on long notes.
                        layoutParams = android.view.ViewGroup.LayoutParams(
                            android.view.ViewGroup.LayoutParams.MATCH_PARENT,
                            android.view.ViewGroup.LayoutParams.MATCH_PARENT,
                        )
                        background = null
                        gravity = Gravity.TOP or Gravity.START
                        inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE or
                            InputType.TYPE_TEXT_FLAG_CAP_SENTENCES or InputType.TYPE_TEXT_FLAG_AUTO_CORRECT
                        isSingleLine = false
                        setHorizontallyScrolling(false)
                        isVerticalScrollBarEnabled = true
                        // Simple line breaking without hyphenation keeps typing in long notes fast.
                        breakStrategy = LineBreaker.BREAK_STRATEGY_SIMPLE
                        hyphenationFrequency = Layout.HYPHENATION_FREQUENCY_NONE
                        setTextSize(TypedValue.COMPLEX_UNIT_SP, 17f)
                        setLineSpacing(0f, 1.2f)
                        val px = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, 18f, resources.displayMetrics).toInt()
                        // Small bottom padding: TextView clips text to its padding, so a large
                        // one hides lines above the keyboard instead of scrolling.
                        setPadding(px, px / 2, px, px / 2)
                        setTextColor(colors.onSurface.toArgb())
                        highlightColor = colors.primary.copy(alpha = 0.3f).toArgb()
                        importantForAutofill = android.view.View.IMPORTANT_FOR_AUTOFILL_NO
                        contentDescription = "Note text"
                        session = NoteSession(
                            path, this, palette(colors, resources.displayMetrics.density),
                            onStatus = { status = it },
                            onConflict = { conflict = true },
                        ).also {
                            it.restyler.imageContext = path to vault
                            it.start(l.text, l.spans, startLine)
                        }
                        // Focus (no soft keyboard pops up) so a hardware keyboard types into the note.
                        post { requestFocus() }
                    }
                },
                // Colours follow light/dark switches (uiMode changes don't recreate the activity).
                update = {
                    it.setTextColor(colors.onSurface.toArgb())
                    it.highlightColor = colors.primary.copy(alpha = 0.3f).toArgb()
                    val p = palette(colors, it.resources.displayMetrics.density)
                    val r = it.restyler
                    if (r != null && r.palette != p) {
                        r.palette = p
                        it.text?.let { e -> r.restyleAll(e) }
                    }
                },
            )
            // A long press on a drawn table cell: the row and column menu, where the finger was.
            tableMenu?.let { (hit, x, y) ->
                val tables = editRef?.tables
                if (tables != null) Box(Modifier.offset { IntOffset(x.toInt(), y.toInt()) }) {
                    TableMenu(
                        tables, hit, expanded = true,
                        onDismiss = { tableMenu = null },
                        before = { saveCell() },
                        onDone = { openCell(it) },
                        editing = false,
                    )
                }
            }
            }
            val editing = cell
            val tables = editRef?.tables
            if (editing != null && tables != null) {
                TableCellBar(tables, editing, cellValue, onValue = { cellValue = it }, save = { saveCell() }, onMove = { openCell(it) })
            } else if (WindowInsets.isImeVisible) {
                // Just above the keyboard, only while it is open.
                if (suggestions.isNotEmpty()) WikiSuggestions(suggestions) { pick(it) }
                FormatBar(editRef, onImage = { imageMenu = true })
            }
            }
        }
    }
}

/** A sync client changed the note while it had unsaved edits: the user picks. */
@Composable
private fun ConflictDialog(onMine: () -> Unit, onTheirs: () -> Unit, onBoth: () -> Unit) {
    AlertDialog(
        onDismissRequest = {},
        title = { Text("Changed on another device") },
        text = {
            Text(
                "This note was changed somewhere else while you were editing it. " +
                    "Keep both saves your version as a separate conflict copy beside it.",
            )
        },
        confirmButton = {
            Column(horizontalAlignment = Alignment.End) {
                TextButton(onClick = onBoth) { Text("Keep both") }
                TextButton(onClick = onMine) { Text("Keep mine") }
                TextButton(onClick = onTheirs) { Text("Use theirs") }
            }
        },
    )
}

/** Live-preview colours from the Material theme. */
private fun palette(c: androidx.compose.material3.ColorScheme, density: Float) = Palette(
    text = c.onSurface.toArgb(),
    muted = c.onSurfaceVariant.toArgb(),
    accent = c.primary.toArgb(),
    codeBg = c.surfaceContainerHighest.toArgb(),
    quoteBar = c.outlineVariant.toArgb(),
    tagBg = c.primaryContainer.toArgb(),
    density = density,
    onAccent = c.onPrimary.toArgb(),
)

/** The text after `[[` on the cursor's line, while a wikilink is being typed. */
private fun wikiQueryAt(edit: NoteEditText): String? {
    val e = edit.text ?: return null
    val cursor = edit.selectionEnd
    if (cursor != edit.selectionStart || cursor < 2) return null
    val lineStart = e.lastIndexOf('\n', cursor - 1) + 1
    val open = e.lastIndexOf("[[", cursor - 1).takeIf { it >= lineStart } ?: return null
    val q = e.substring(open + 2, cursor)
    return q.takeIf { it.length <= 80 && it.none { c -> c in "]|#[" } }
}

private fun openExternal(ctx: android.content.Context, uri: Uri, type: String?) {
    val intent = Intent(Intent.ACTION_VIEW).setDataAndType(uri, type)
        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
    try {
        ctx.startActivity(intent)
    } catch (_: ActivityNotFoundException) {
        Toast.makeText(ctx, "No app can open this", Toast.LENGTH_SHORT).show()
    }
}

/** Note names for the `[[` being typed: one scrolling row just above the format bar. */
@Composable
private fun WikiSuggestions(items: List<NoteSuggestion>, onPick: (NoteSuggestion) -> Unit) {
    Surface(color = MaterialTheme.colorScheme.surfaceContainer) {
        LazyRow(
            Modifier.fillMaxWidth().height(48.dp),
            contentPadding = PaddingValues(horizontal = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            items(items, key = { it.rel }) { s ->
                SuggestionChip(
                    onClick = { onPick(s) },
                    label = {
                        Text(
                            if (s.rel != s.name) "${s.name}  ·  ${s.rel.substringBeforeLast('/')}" else s.name,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    },
                )
            }
        }
    }
}

private fun stamp(): String = java.text.SimpleDateFormat("yyyy-MM-dd HHmmss", java.util.Locale.ROOT).format(java.util.Date())
