package io.github.michaelmassoni.jotdown

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.outlined.Description
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import uniffi.jotdown_ffi.NoteIndex
import uniffi.jotdown_ffi.SearchHit

/**
 * Search and quick open in one: the Linux sidebar filter's rules (core
 * `search::filter_notes`): names containing the text first, then notes
 * whose text contains it, then fuzzy name matches; `#tag` lists tagged
 * notes. Names match at once; text matches once the texts have loaded.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SearchScreen(vault: String, onOpen: (String) -> Unit, onClose: () -> Unit) {
    var query by rememberSaveable { mutableStateOf("") }
    var index by remember { mutableStateOf<NoteIndex?>(null) }
    var textsReady by remember { mutableStateOf(false) }
    var hits by remember { mutableStateOf<List<SearchHit>>(emptyList()) }
    val focus = remember { FocusRequester() }
    val muted = MaterialTheme.colorScheme.onSurfaceVariant

    BackHandler(onBack = onClose)
    LaunchedEffect(vault) {
        val t0 = System.nanoTime()
        val idx = withContext(Dispatchers.IO) { NoteIndex(vault) }
        NoteSession.perf { "search index: ${idx.noteCount()} notes listed in ${(System.nanoTime() - t0) / 1000} µs" }
        index = idx
        withContext(Dispatchers.IO) { idx.loadTexts() }
        NoteSession.perf { "search index: texts loaded after ${(System.nanoTime() - t0) / 1000} µs" }
        textsReady = true
    }
    LaunchedEffect(query, index, textsReady) {
        val idx = index ?: return@LaunchedEffect
        if (query.isBlank()) {
            hits = emptyList()
            return@LaunchedEffect
        }
        delay(60) // typing: only search once the keys pause
        val t1 = System.nanoTime()
        hits = withContext(Dispatchers.IO) { idx.search(query, 100u) }
        NoteSession.perf { "search \"$query\": ${hits.size} hits in ${(System.nanoTime() - t1) / 1000} µs" }
    }
    LaunchedEffect(Unit) { focus.requestFocus() }

    Scaffold(
        topBar = {
            TopAppBar(
                navigationIcon = { IconButton(onClick = onClose) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") } },
                title = {
                    TextField(
                        value = query,
                        onValueChange = { query = it },
                        placeholder = { Text("Search notes or #tag") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth().focusRequester(focus),
                        colors = TextFieldDefaults.colors(
                            focusedContainerColor = Color.Transparent,
                            unfocusedContainerColor = Color.Transparent,
                        ),
                        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                        keyboardActions = KeyboardActions(onSearch = { hits.firstOrNull()?.let { onOpen(it.path) } }),
                    )
                },
                actions = {
                    if (query.isNotEmpty()) IconButton(onClick = { query = "" }) { Icon(Icons.Filled.Close, "Clear") }
                },
            )
        },
    ) { pad ->
        Column(Modifier.padding(pad).imePadding().fillMaxSize()) {
            val idx = index
            when {
                idx == null -> {}
                query.isBlank() -> Text(
                    "Search ${idx.noteCount()} notes by name or text. #tag lists tagged notes.",
                    Modifier.padding(24.dp),
                    color = muted,
                )
                hits.isEmpty() && textsReady -> Text("No matches", Modifier.padding(24.dp), color = muted)
            }
            if (!textsReady && query.isNotBlank()) {
                Text("Matching names; note text is still loading…", Modifier.padding(horizontal = 16.dp), color = muted, style = MaterialTheme.typography.bodySmall)
            }
            LazyColumn(Modifier.fillMaxSize()) {
                items(hits, key = { it.path }) { h ->
                    Row(
                        Modifier.fillMaxWidth().clickable { onOpen(h.path) }.padding(horizontal = 16.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.Top,
                    ) {
                        Icon(Icons.Outlined.Description, null, tint = muted, modifier = Modifier.padding(top = 2.dp))
                        Spacer(Modifier.width(14.dp))
                        Column {
                            Text(h.name, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            if (h.folder.isNotEmpty()) {
                                Text(h.folder, style = MaterialTheme.typography.bodySmall, color = muted, maxLines = 1, overflow = TextOverflow.StartEllipsis)
                            }
                            h.snippet?.let {
                                Text(it, style = MaterialTheme.typography.bodySmall, color = muted, maxLines = 2, overflow = TextOverflow.Ellipsis)
                            }
                        }
                    }
                }
            }
        }
    }
}
