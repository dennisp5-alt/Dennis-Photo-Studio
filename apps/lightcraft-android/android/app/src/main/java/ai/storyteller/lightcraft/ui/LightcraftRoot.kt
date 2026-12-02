package ai.storyteller.lightcraft.ui

import androidx.activity.compose.BackHandler
import androidx.compose.animation.Crossfade
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** The library grid, or the editor when a photo is open; snackbars for both. */
@Composable
fun LightcraftRoot(vm: AppViewModel, onPickPhotos: () -> Unit, onPickFiles: () -> Unit, onCamera: () -> Unit) {
    val snackbar = remember { SnackbarHostState() }
    // kept here so the grids' scroll positions (the library's and the phone Gallery's) survive
    // a visit to the editor: back from a photo, the gallery is where it was left
    val grid = rememberLazyListState()
    val deviceGrid = rememberLazyListState()
    LaunchedEffect(vm) {
        for (m in vm.messages) {
            // Detail/Texture/Auto confirmations are deliberately transient,
            // without changing the time allowed for errors or Undo actions.
            val quickDismiss = if (m.brief && m.actionLabel == null) launch {
                delay(1300)
                snackbar.currentSnackbarData?.takeIf {
                    it.visuals.message == m.text
                }?.dismiss()
            } else null
            val result = snackbar.showSnackbar(
                m.text,
                actionLabel = m.actionLabel,
                withDismissAction = m.actionLabel == null && !m.brief,
                duration = if (m.actionLabel != null) SnackbarDuration.Long else SnackbarDuration.Short,
            )
            quickDismiss?.cancel()
            if (result == SnackbarResult.ActionPerformed) m.action?.invoke()
        }
    }
    val editor = vm.editor
    // the library's message (and its Undo) stays with the library
    LaunchedEffect(editor != null) { if (editor != null) snackbar.currentSnackbarData?.dismiss() }
    // the editor fading out still needs the photo it showed
    val last = remember { arrayOfNulls<EditorState>(1) }
    if (editor != null) last[0] = editor
    BackHandler(enabled = editor != null) { vm.back() }
    Box {
        Crossfade(targetState = editor != null, label = "screen") { editing ->
            val ed = if (editing) vm.editor ?: last[0] else null
            if (ed == null) LibraryScreen(vm, snackbar, grid, deviceGrid, onPickPhotos, onPickFiles, onCamera) else EditorScreen(vm, ed, snackbar)
        }
        if (vm.slideshow != null) Slideshow(vm)
    }
}
