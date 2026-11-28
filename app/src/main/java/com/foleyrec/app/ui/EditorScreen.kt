@file:OptIn(ExperimentalMaterial3Api::class)

package com.foleyrec.app.ui

import android.Manifest
import android.content.ClipData
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.view.SurfaceHolder
import android.view.SurfaceView
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.drag
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Share
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.foleyrec.app.data.CueGroup
import com.foleyrec.app.data.Project
import com.foleyrec.app.data.Settings
import com.foleyrec.app.data.ShownCue
import com.foleyrec.app.data.Take
import com.foleyrec.app.util.Timecode
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.util.Locale

@Composable
fun EditorScreen(vm: EditorViewModel, onBack: () -> Unit) {
    val ui by vm.ui.collectAsStateWithLifecycle()
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val snackbar = remember { SnackbarHostState() }

    var editingTake by remember { mutableStateOf<Take?>(null) }
    var deletingTake by remember { mutableStateOf<Take?>(null) }
    var showSettings by remember { mutableStateOf(false) }
    var renaming by remember { mutableStateOf(false) }
    var pendingSave by remember { mutableStateOf<File?>(null) }

    LaunchedEffect(ui.message) {
        ui.message?.let {
            snackbar.showSnackbar(it)
            vm.messageShown()
        }
    }

    // The screen stays awake while you work; the mic never stays open in the background.
    val view = LocalView.current
    DisposableEffect(view) {
        view.keepScreenOn = true
        onDispose { view.keepScreenOn = false }
    }
    LifecycleEventEffect(Lifecycle.Event.ON_STOP) { vm.onBackground() }
    LifecycleEventEffect(Lifecycle.Event.ON_START) { vm.onForeground() }

    val busy = ui.rec != RecState.Idle
    BackHandler {
        if (busy) vm.stopRecording() else onBack()
    }

    val micPermission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) vm.startRecording() else vm.say("FoleyRec needs the microphone to record sounds")
    }
    val relinkPicker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) vm.relinkVideo(uri)
    }
    val cuePicker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) vm.importCues(uri)
    }
    val saveZip = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/zip")) { dest ->
        val zip = pendingSave
        pendingSave = null
        if (dest != null && zip != null) {
            scope.launch {
                val ok = withContext(Dispatchers.IO) {
                    try {
                        context.contentResolver.openOutputStream(dest)?.use { out -> zip.inputStream().use { it.copyTo(out) } } != null
                    } catch (_: Exception) {
                        false
                    }
                }
                vm.say(if (ok) "Saved. Import it in Blender with File > Import > FoleyRec" else "Couldn't save the file")
            }
        }
    }

    val onRecordPressed: () -> Unit = {
        when {
            busy -> vm.stopRecording()
            ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED -> vm.startRecording()
            else -> micPermission.launch(Manifest.permission.RECORD_AUDIO)
        }
    }
    val actions = EditorActions(
        onBack = { if (busy) vm.stopRecording() else onBack() },
        onShare = { scope.launch { vm.exportZip()?.let { shareZip(context, it) } } },
        onSaveZip = {
            scope.launch {
                vm.exportZip()?.let {
                    pendingSave = it
                    saveZip.launch(it.name)
                }
            }
        },
        onRename = { renaming = true },
        onSettings = { showSettings = true },
        onRelink = { relinkPicker.launch(arrayOf("video/*")) },
        // Any type: file managers disagree about what a .json file is.
        onImportCues = { cuePicker.launch(arrayOf("*/*")) },
        onRecord = onRecordPressed,
        onEditTake = { editingTake = it },
        onDeleteTake = { deletingTake = it },
    )

    // Cue markers currently on show (empty when there are none or they are switched off).
    val cues = remember(ui.project?.cueGroups, ui.project?.cueView) { ui.project?.visibleCues().orEmpty() }

    Box(
        Modifier
            .fillMaxSize()
            .background(MaterialTheme.colorScheme.background)
            .windowInsetsPadding(WindowInsets.safeDrawing),
    ) {
        BoxWithConstraints(Modifier.fillMaxSize()) {
            if (maxWidth > maxHeight) {
                // Landscape: picture fills the left, everything else scrolls in a side panel.
                Row(Modifier.fillMaxSize()) {
                    Column(Modifier.weight(1f).fillMaxHeight()) {
                        VideoPane(vm, ui, actions, cues, Modifier.weight(1f).fillMaxWidth())
                        if (cues.isNotEmpty()) CueLane(vm, ui, cues, Modifier.padding(horizontal = 8.dp, vertical = 4.dp))
                    }
                    Column(Modifier.width(380.dp).fillMaxHeight()) {
                        EditorTopBar(ui, actions)
                        LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 16.dp)) {
                            item(key = "controls") { Controls(vm, ui, actions) }
                            takeItems(vm, ui, actions)
                        }
                    }
                }
            } else {
                Column(Modifier.fillMaxSize()) {
                    EditorTopBar(ui, actions)
                    VideoPane(vm, ui, actions, cues, Modifier.fillMaxWidth().heightIn(max = this@BoxWithConstraints.maxHeight * 0.42f))
                    // Directly under the picture, so it is in view while watching the action.
                    if (cues.isNotEmpty()) CueLane(vm, ui, cues, Modifier.padding(start = 16.dp, end = 16.dp, top = 8.dp))
                    Controls(vm, ui, actions)
                    HorizontalDivider()
                    LazyColumn(Modifier.fillMaxWidth().weight(1f), contentPadding = PaddingValues(bottom = 16.dp)) {
                        takeItems(vm, ui, actions)
                    }
                }
            }
        }
        SnackbarHost(snackbar, Modifier.align(Alignment.BottomCenter))
    }

    editingTake?.let { take ->
        TakeDialog(
            take = take,
            groups = ui.project?.cueGroups.orEmpty(),
            onSave = { name, notes, offset, group ->
                vm.updateTake(take.id, name, notes, offset, group)
                editingTake = null
            },
            onDismiss = { editingTake = null },
        )
    }

    deletingTake?.let { take ->
        AlertDialog(
            onDismissRequest = { deletingTake = null },
            title = { Text("Delete “${take.name}”?") },
            text = { Text("The recording will be permanently removed.") },
            confirmButton = {
                TextButton(onClick = {
                    vm.deleteTake(take)
                    deletingTake = null
                }) { Text("Delete", color = MaterialTheme.colorScheme.error) }
            },
            dismissButton = { TextButton(onClick = { deletingTake = null }) { Text("Cancel") } },
        )
    }

    if (renaming) {
        TextInputDialog(
            title = "Rename project",
            initial = ui.project?.name.orEmpty(),
            confirmLabel = "Rename",
            onConfirm = {
                vm.renameProject(it)
                renaming = false
            },
            onDismiss = { renaming = false },
        )
    }

    if (showSettings) {
        SettingsDialog(
            settings = vm.settings,
            fps = ui.project?.video?.fps ?: 24.0,
            onFps = vm::setFps,
            onDismiss = { showSettings = false },
        )
    }
}

private class EditorActions(
    val onBack: () -> Unit,
    val onShare: () -> Unit,
    val onSaveZip: () -> Unit,
    val onRename: () -> Unit,
    val onSettings: () -> Unit,
    val onRelink: () -> Unit,
    val onImportCues: () -> Unit,
    val onRecord: () -> Unit,
    val onEditTake: (Take) -> Unit,
    val onDeleteTake: (Take) -> Unit,
)

private fun shareZip(context: Context, zip: File) {
    val uri = FileProvider.getUriForFile(context, "${context.packageName}.files", zip)
    val send = Intent(Intent.ACTION_SEND).apply {
        type = "application/zip"
        putExtra(Intent.EXTRA_STREAM, uri)
        clipData = ClipData.newRawUri(zip.name, uri)
        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    }
    context.startActivity(Intent.createChooser(send, "Send takes to your computer"))
}

// ------------------------------------------------------------------ top bar

@Composable
private fun EditorTopBar(ui: EditorUi, actions: EditorActions) {
    var menu by remember { mutableStateOf(false) }
    val idle = ui.rec == RecState.Idle
    TopAppBar(
        title = { Text(ui.project?.name.orEmpty(), maxLines = 1, overflow = TextOverflow.Ellipsis) },
        navigationIcon = {
            IconButton(onClick = actions.onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = "Back to projects") }
        },
        actions = {
            IconButton(onClick = actions.onShare, enabled = idle) { Icon(Icons.Default.Share, contentDescription = "Share takes") }
            Box {
                IconButton(onClick = { menu = true }, enabled = idle) { Icon(Icons.Default.MoreVert, contentDescription = "More") }
                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    DropdownMenuItem(text = { Text("Save ZIP to…") }, onClick = {
                        menu = false
                        actions.onSaveZip()
                    })
                    DropdownMenuItem(text = { Text(if (ui.project?.cueGroups.isNullOrEmpty()) "Import cues…" else "Replace cues…") }, onClick = {
                        menu = false
                        actions.onImportCues()
                    })
                    DropdownMenuItem(text = { Text("Settings") }, onClick = {
                        menu = false
                        actions.onSettings()
                    })
                    DropdownMenuItem(text = { Text("Rename project") }, onClick = {
                        menu = false
                        actions.onRename()
                    })
                    DropdownMenuItem(text = { Text("Choose a different video file") }, onClick = {
                        menu = false
                        actions.onRelink()
                    })
                }
            }
        },
        windowInsets = WindowInsets(0, 0, 0, 0),
        colors = TopAppBarDefaults.topAppBarColors(containerColor = MaterialTheme.colorScheme.background),
    )
}

// ------------------------------------------------------------------ video

@Composable
private fun VideoPane(vm: EditorViewModel, ui: EditorUi, actions: EditorActions, cues: List<ShownCue>, modifier: Modifier = Modifier) {
    Box(modifier.background(Color.Black), contentAlignment = Alignment.Center) {
        val player = vm.player
        if (player != null && ui.videoError == null) {
            key(player) {
                AndroidView(
                    factory = { ctx ->
                        SurfaceView(ctx).also { view ->
                            player.setVideoSurfaceView(view)
                            // Registered after the player's own callback, so the player already
                            // has the new surface when this runs (rotation, return from background).
                            view.holder.addCallback(object : SurfaceHolder.Callback {
                                override fun surfaceCreated(holder: SurfaceHolder) = vm.onSurfaceReady()
                                override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) = Unit
                                override fun surfaceDestroyed(holder: SurfaceHolder) = Unit
                            })
                        }
                    },
                    onRelease = {
                        try {
                            player.clearVideoSurfaceView(it)
                        } catch (_: Exception) {
                        }
                    },
                    modifier = Modifier.aspectRatio(ui.aspect.coerceIn(0.2f, 5f)),
                )
            }
        } else {
            // Keeps the pane's shape when there is no picture.
            Box(Modifier.aspectRatio(ui.aspect.coerceIn(0.2f, 5f)))
        }

        if (ui.videoError != null) {
            Column(Modifier.padding(24.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                Text(ui.videoError, textAlign = TextAlign.Center, color = Color.White)
                Spacer(Modifier.height(12.dp))
                Button(onClick = actions.onRelink) { Text("Find the video") }
            }
        }

        when (val rec = ui.rec) {
            is RecState.Countdown -> Text(
                rec.secondsLeft.toString(),
                fontSize = 96.sp,
                fontWeight = FontWeight.Bold,
                color = Color.White,
            )

            is RecState.Recording -> {
                RecBadge(vm, rec.startMs, Modifier.align(Alignment.TopStart).padding(10.dp))
                LevelMeter(vm, Modifier.align(Alignment.BottomCenter).fillMaxWidth().height(6.dp))
            }

            RecState.Starting, RecState.Saving -> Unit
            RecState.Idle -> Unit
        }

        if (cues.isNotEmpty() && ui.videoError == null) {
            CueCountdown(vm, ui, cues, Modifier.align(Alignment.TopEnd).padding(10.dp))
        }
    }
}

@Composable
private fun RecBadge(vm: EditorViewModel, startMs: Long, modifier: Modifier = Modifier) {
    val position by vm.positionMs.collectAsStateWithLifecycle()
    val elapsed = (position - startMs).coerceAtLeast(0)
    Row(
        modifier
            .clip(RoundedCornerShape(50))
            .background(Color.Black.copy(alpha = 0.6f))
            .padding(horizontal = 10.dp, vertical = 5.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(10.dp).clip(CircleShape).background(RecRed))
        Spacer(Modifier.width(6.dp))
        Text(
            String.format(Locale.US, "REC %d:%04.1f", elapsed / 60_000, (elapsed % 60_000) / 1000.0),
            color = Color.White,
            fontFamily = FontFamily.Monospace,
            fontSize = 13.sp,
        )
    }
}

@Composable
private fun LevelMeter(vm: EditorViewModel, modifier: Modifier = Modifier) {
    val level by vm.level.collectAsStateWithLifecycle()
    Canvas(modifier.semantics { contentDescription = "Microphone level" }) {
        drawRect(Color.Black.copy(alpha = 0.5f))
        // Square-root scale: quiet foley still moves the bar visibly.
        val shown = kotlin.math.sqrt(level.coerceIn(0f, 1f))
        drawRect(if (level > 0.97f) RecRed else TakeTeal, size = Size(size.width * shown, size.height))
    }
}

// ------------------------------------------------------------------ controls

@Composable
private fun Controls(vm: EditorViewModel, ui: EditorUi, actions: EditorActions) {
    val idle = ui.rec == RecState.Idle
    val ready = idle && ui.videoError == null && ui.durationMs > 0
    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp)) {
        Spacer(Modifier.height(10.dp))
        PositionReadout(vm, ui)
        Spacer(Modifier.height(6.dp))
        Timeline(vm, ui, enabled = ready)
        Spacer(Modifier.height(6.dp))

        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
            StepButton("−1 s", "Back one second", ready) { vm.stepMs(-1000) }
            StepButton("−1 f", "Back one frame", ready) { vm.stepFrames(-1) }
            FilledTonalIconButton(onClick = vm::togglePlay, enabled = ready, modifier = Modifier.size(52.dp)) {
                if (ui.isPlaying) Icon(AppIcons.Pause, contentDescription = "Pause")
                else Icon(Icons.Default.PlayArrow, contentDescription = "Play", modifier = Modifier.size(30.dp))
            }
            StepButton("+1 f", "Forward one frame", ready) { vm.stepFrames(1) }
            StepButton("+1 s", "Forward one second", ready) { vm.stepMs(1000) }
        }

        Spacer(Modifier.height(10.dp))
        Box(Modifier.fillMaxWidth()) {
            Column(Modifier.align(Alignment.Center), horizontalAlignment = Alignment.CenterHorizontally) {
                RecordButton(active = !idle, enabled = ui.rec != RecState.Saving && (ready || !idle), onClick = actions.onRecord)
                Spacer(Modifier.height(6.dp))
                Text(
                    when (ui.rec) {
                        RecState.Idle -> "Record from here"
                        is RecState.Countdown -> "Get ready… tap to cancel"
                        RecState.Starting -> "Starting…"
                        is RecState.Recording -> "Recording. Tap to stop"
                        RecState.Saving -> "Saving…"
                    },
                    style = MaterialTheme.typography.labelLarge,
                    color = if (ui.rec is RecState.Recording) RecRed else MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            // Cue controls use the empty space either side of the record button.
            val project = ui.project
            if (project != null && project.cueGroups.isNotEmpty()) {
                CueGroupPicker(
                    project = project,
                    enabled = idle,
                    onPick = vm::setCueView,
                    modifier = Modifier.align(Alignment.TopStart).widthIn(max = 128.dp),
                )
                if (project.cueView != Project.CUES_HIDDEN) {
                    Row(Modifier.align(Alignment.TopEnd), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        CueJumpButton("◀", "Go to just before the previous cue", ready) { vm.jumpToCue(forward = false) }
                        CueJumpButton("▶", "Go to just before the next cue", ready) { vm.jumpToCue(forward = true) }
                    }
                }
            }
        }
        Spacer(Modifier.height(12.dp))
    }
}

@Composable
private fun PositionReadout(vm: EditorViewModel, ui: EditorUi) {
    val position = smoothPlayhead(vm, ui.isPlaying)
    val fps = ui.project?.video?.fps ?: 24.0
    // Parked: the frame on screen. Rolling: the frame being passed through.
    val frame = if (ui.isPlaying) Timecode.frameDuringPlayback(position, fps) else Timecode.frameAt(position, fps)
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Text(
            Timecode.format(position),
            fontFamily = FontFamily.Monospace,
            fontSize = 26.sp,
            fontWeight = FontWeight.Medium,
            maxLines = 1,
            softWrap = false,
        )
        Spacer(Modifier.weight(1f))
        // Two short lines rather than one long one: the side panel in landscape is narrow.
        Column(horizontalAlignment = Alignment.End) {
            Text(
                "frame $frame",
                fontFamily = FontFamily.Monospace,
                fontSize = 15.sp,
                maxLines = 1,
                softWrap = false,
            )
            Text(
                "${Timecode.formatFps(fps)} fps  ·  ${Timecode.format(ui.durationMs).substringBefore('.')} long",
                fontFamily = FontFamily.Monospace,
                fontSize = 12.sp,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                softWrap = false,
            )
        }
    }
}

/**
 * Whole-video scrub bar. Teal blocks are takes, the red block is the recording in progress.
 * Touch anywhere and drag: the picture follows the finger.
 */
@Composable
private fun Timeline(vm: EditorViewModel, ui: EditorUi, enabled: Boolean) {
    val position by vm.positionMs.collectAsStateWithLifecycle()
    val duration = ui.durationMs
    val takes = ui.project?.takes.orEmpty()
    val solo = ui.soloTakeId
    val cues = remember(ui.project?.cueGroups, ui.project?.cueView) { ui.project?.visibleCues().orEmpty() }
    val rec = ui.rec
    val trackColor = MaterialTheme.colorScheme.surfaceContainerHigh
    val headColor = if (enabled || rec is RecState.Recording) Color.White else MaterialTheme.colorScheme.outline

    Canvas(
        Modifier
            .fillMaxWidth()
            .height(56.dp)
            .semantics { contentDescription = "Video timeline" }
            .pointerInput(duration, enabled) {
                if (!enabled || duration <= 0) return@pointerInput
                fun msAt(x: Float): Long = ((x / size.width).coerceIn(0f, 1f) * duration).toLong()
                awaitEachGesture {
                    val down = awaitFirstDown(requireUnconsumed = false)
                    var ms = msAt(down.position.x)
                    vm.scrubTo(ms)
                    try {
                        drag(down.id) { change ->
                            ms = msAt(change.position.x)
                            vm.scrubTo(ms)
                            change.consume()
                        }
                    } finally {
                        // Also runs when the gesture is cut off (rotation, record pressed with
                        // another finger), so the player never stays in scrubbing mode.
                        vm.scrubFinished(ms)
                    }
                }
            },
    ) {
        val w = size.width
        val top = size.height * 0.28f
        val h = size.height * 0.5f
        drawRoundRect(trackColor, Offset(0f, top), Size(w, h), CornerRadius(8.dp.toPx()))
        if (duration <= 0) return@Canvas

        fun x(ms: Long): Float = (ms.toFloat() / duration).coerceIn(0f, 1f) * w
        val minBlock = 3.dp.toPx()
        for (take in takes) {
            val x0 = x(take.placedStartMs)
            val x1 = x(take.placedEndMs)
            val silent = if (solo != null) take.id != solo else take.muted
            drawRect(TakeTeal.copy(alpha = if (silent) 0.18f else 0.6f), Offset(x0, top), Size((x1 - x0).coerceAtLeast(minBlock), h))
        }
        for (cue in cues) {
            val cx = x(cue.timeMs)
            drawLine(cueColor(cue.color), Offset(cx, top - 5.dp.toPx()), Offset(cx, top + h * 0.35f), strokeWidth = 2.dp.toPx())
        }
        if (rec is RecState.Recording) {
            val x0 = x(rec.startMs)
            drawRect(RecRed.copy(alpha = 0.8f), Offset(x0, top), Size((x(position) - x0).coerceAtLeast(minBlock), h))
        }

        val px = x(position)
        drawLine(headColor, Offset(px, 0f), Offset(px, size.height), strokeWidth = 2.dp.toPx())
        drawCircle(headColor, radius = 5.dp.toPx(), center = Offset(px, 5.dp.toPx()))
    }
}

@Composable
private fun StepButton(label: String, description: String, enabled: Boolean, onClick: () -> Unit) {
    FilledTonalButton(
        onClick = onClick,
        enabled = enabled,
        contentPadding = PaddingValues(horizontal = 12.dp),
        modifier = Modifier.height(44.dp).semantics { contentDescription = description },
    ) {
        Text(label, fontFamily = FontFamily.Monospace)
    }
}

@Composable
private fun CueJumpButton(glyph: String, description: String, enabled: Boolean, onClick: () -> Unit) {
    FilledTonalButton(
        onClick = onClick,
        enabled = enabled,
        contentPadding = PaddingValues(0.dp),
        modifier = Modifier.size(width = 44.dp, height = 40.dp).semantics { contentDescription = description },
    ) {
        Text(glyph)
    }
}

/** The big red button, shared with the plain recorder. [active] shows the stop square. */
@Composable
fun RecordButton(active: Boolean, enabled: Boolean, onClick: () -> Unit) {
    Box(
        Modifier
            .size(76.dp)
            .clip(CircleShape)
            .background(Color.White.copy(alpha = if (enabled) 0.92f else 0.3f))
            .clickable(enabled = enabled, onClick = onClick)
            .semantics { contentDescription = if (active) "Stop recording" else "Record" },
        contentAlignment = Alignment.Center,
    ) {
        val red = if (enabled) RecRed else RecRed.copy(alpha = 0.4f)
        if (active) {
            Box(Modifier.size(28.dp).clip(RoundedCornerShape(6.dp)).background(red))
        } else {
            Box(Modifier.size(60.dp).clip(CircleShape).background(red))
        }
    }
}

// ------------------------------------------------------------------ takes

private fun LazyListScope.takeItems(vm: EditorViewModel, ui: EditorUi, actions: EditorActions) {
    val project = ui.project ?: return
    val takes = project.takes
    val idle = ui.rec == RecState.Idle
    item(key = "takes-header") {
        Text(
            if (takes.isEmpty()) "No takes yet" else "Takes  ·  ${takes.size}",
            style = MaterialTheme.typography.titleSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 14.dp, bottom = 6.dp),
        )
        if (takes.isEmpty()) {
            Text(
                "Scroll the video to where a sound belongs, press the red button, and make the sound while the video plays. " +
                    "Each take remembers exactly where it started.",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(horizontal = 16.dp),
            )
        }
    }
    items(takes, key = { it.id }) { take ->
        TakeRow(
            take = take,
            group = project.cueGroups.firstOrNull { it.id == take.group },
            enabled = idle,
            solo = ui.soloTakeId == take.id,
            silent = if (ui.soloTakeId != null) ui.soloTakeId != take.id else take.muted,
            onSeek = { vm.seekToTake(take) },
            onPlay = { vm.previewTake(take) },
            onSolo = { vm.toggleSolo(take) },
            onMute = { vm.toggleMute(take) },
            onEdit = { actions.onEditTake(take) },
            onDelete = { actions.onDeleteTake(take) },
        )
    }
}

@Composable
private fun TakeRow(
    take: Take,
    group: CueGroup?,
    enabled: Boolean,
    solo: Boolean,
    silent: Boolean,
    onSeek: () -> Unit,
    onPlay: () -> Unit,
    onSolo: () -> Unit,
    onMute: () -> Unit,
    onEdit: () -> Unit,
    onDelete: () -> Unit,
) {
    var menu by remember { mutableStateOf(false) }
    // A take that will not be heard is drawn faded, the way a muted track is in an editor.
    val fade = if (silent) 0.45f else 1f
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainer,
        shape = RoundedCornerShape(12.dp),
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 12.dp, vertical = 4.dp)
            .clickable(enabled = enabled, onClick = onSeek),
    ) {
        Row(Modifier.padding(start = 4.dp, end = 2.dp, top = 6.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            IconButton(onClick = onPlay, enabled = enabled) {
                Icon(Icons.Default.PlayArrow, contentDescription = "Play ${take.name} with the video", tint = TakeTeal)
            }
            Column(Modifier.weight(1f).alpha(fade)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(take.name, style = MaterialTheme.typography.bodyLarge, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                    if (group != null) {
                        // Which event group this sound belongs to.
                        Spacer(Modifier.width(8.dp))
                        Box(Modifier.size(8.dp).clip(CircleShape).background(cueColor(group.color)))
                        Spacer(Modifier.width(4.dp))
                        Text(group.name, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
                val nudge = if (take.offsetMs != 0) "  ·  ${if (take.offsetMs > 0) "+" else "−"}${kotlin.math.abs(take.offsetMs)} ms" else ""
                Text(
                    "${Timecode.format(take.startMs)}  ·  f${take.startFrame}  ·  ${Timecode.formatLength(take.durationMs)}$nudge",
                    style = MaterialTheme.typography.bodySmall,
                    fontFamily = FontFamily.Monospace,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (take.notes.isNotBlank()) {
                    Text(
                        take.notes,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            TrackToggle("S", "Solo ${take.name}: hear only this take", on = solo, onColor = Color(0xFFF5C542), onClick = onSolo)
            TrackToggle("M", "Mute ${take.name}", on = take.muted, onColor = RecRed, onClick = onMute)
            Box {
                IconButton(onClick = { menu = true }, enabled = enabled) {
                    Icon(Icons.Default.MoreVert, contentDescription = "More for ${take.name}")
                }
                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    DropdownMenuItem(
                        text = { Text("Edit") },
                        leadingIcon = { Icon(Icons.Default.Edit, contentDescription = null) },
                        onClick = {
                            menu = false
                            onEdit()
                        },
                    )
                    DropdownMenuItem(
                        text = { Text("Delete") },
                        leadingIcon = { Icon(Icons.Default.Delete, contentDescription = null) },
                        onClick = {
                            menu = false
                            onDelete()
                        },
                    )
                }
            }
        }
    }
}

/** The S / M buttons of a mixing desk: lit when engaged. Usable while the video plays. */
@Composable
private fun TrackToggle(letter: String, description: String, on: Boolean, onColor: Color, onClick: () -> Unit) {
    Box(
        Modifier
            .padding(horizontal = 3.dp)
            .size(36.dp)
            .clip(RoundedCornerShape(8.dp))
            .background(if (on) onColor else MaterialTheme.colorScheme.surfaceContainerHigh)
            .clickable(onClick = onClick)
            .semantics { contentDescription = description },
        contentAlignment = Alignment.Center,
    ) {
        Text(
            letter,
            fontWeight = FontWeight.Bold,
            fontSize = 14.sp,
            color = if (on) Color.Black else MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

// ------------------------------------------------------------------ dialogs

@Composable
private fun TakeDialog(
    take: Take,
    groups: List<CueGroup>,
    onSave: (name: String, notes: String, offsetMs: Int, group: String) -> Unit,
    onDismiss: () -> Unit,
) {
    var group by remember { mutableStateOf(take.group.takeIf { id -> groups.any { it.id == id } }.orEmpty()) }
    var groupMenu by remember { mutableStateOf(false) }
    var name by remember { mutableStateOf(take.name) }
    var notes by remember { mutableStateOf(take.notes) }
    var offset by remember { mutableStateOf(take.offsetMs.toString()) }
    val offsetValue = offset.trim().toIntOrNull()?.takeIf { it in -5000..5000 }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Edit take") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                OutlinedTextField(name, { name = it }, label = { Text("Name") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                OutlinedTextField(notes, { notes = it }, label = { Text("Notes") }, maxLines = 3, modifier = Modifier.fillMaxWidth())
                if (groups.isNotEmpty()) {
                    val current = groups.firstOrNull { it.id == group }
                    Column {
                        Text("Event group", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        Spacer(Modifier.height(4.dp))
                        Box {
                            FilledTonalButton(onClick = { groupMenu = true }, modifier = Modifier.fillMaxWidth()) {
                                if (current != null) {
                                    Box(Modifier.size(10.dp).clip(CircleShape).background(cueColor(current.color)))
                                    Spacer(Modifier.width(8.dp))
                                }
                                Text(current?.name ?: "No group", maxLines = 1, overflow = TextOverflow.Ellipsis)
                            }
                            DropdownMenu(expanded = groupMenu, onDismissRequest = { groupMenu = false }) {
                                DropdownMenuItem(text = { Text("No group") }, onClick = {
                                    group = ""
                                    groupMenu = false
                                })
                                for (g in groups) {
                                    DropdownMenuItem(
                                        text = { Text(g.name) },
                                        leadingIcon = { Box(Modifier.size(10.dp).clip(CircleShape).background(cueColor(g.color))) },
                                        onClick = {
                                            group = g.id
                                            groupMenu = false
                                        },
                                    )
                                }
                            }
                        }
                        Text(
                            "In Blender, the sounds of one group are gathered under one object you can move as a whole.",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.padding(top = 4.dp),
                        )
                    }
                }
                Row(verticalAlignment = Alignment.CenterVertically) {
                    FilledTonalButton(onClick = { offset = ((offsetValue ?: 0) - 10).toString() }, contentPadding = PaddingValues(0.dp), modifier = Modifier.size(48.dp)) { Text("−10") }
                    OutlinedTextField(
                        offset,
                        { offset = it },
                        label = { Text("Nudge (ms)") },
                        singleLine = true,
                        isError = offsetValue == null,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Text),
                        modifier = Modifier.weight(1f).padding(horizontal = 8.dp),
                    )
                    FilledTonalButton(onClick = { offset = ((offsetValue ?: 0) + 10).toString() }, contentPadding = PaddingValues(0.dp), modifier = Modifier.size(48.dp)) { Text("+10") }
                }
                Text(
                    "Nudge shifts where this sound lands on the video. Positive is later. The recording itself is not changed.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        },
        confirmButton = {
            TextButton(enabled = name.isNotBlank() && offsetValue != null, onClick = { onSave(name, notes, offsetValue ?: 0, group) }) { Text("Save") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

@Composable
private fun SettingsDialog(settings: Settings, fps: Double, onFps: (Double) -> Unit, onDismiss: () -> Unit) {
    var mute by remember { mutableStateOf(settings.muteWhileRecording) }
    var countdown by remember { mutableStateOf(settings.countdownSec > 0) }
    var raw by remember { mutableStateOf(settings.rawInput) }
    var hearTakes by remember { mutableStateOf(settings.playTakes) }
    var flac by remember { mutableStateOf(settings.shareAsFlac) }
    var fpsText by remember { mutableStateOf(Timecode.formatFps(fps)) }
    var offsetText by remember { mutableStateOf(settings.defaultOffsetMs.toString()) }
    val fpsValue = fpsText.trim().replace(',', '.').toDoubleOrNull()?.takeIf { it in 1.0..480.0 }
    val offsetValue = offsetText.trim().toIntOrNull()?.takeIf { it in -2000..2000 }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Settings") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                SettingSwitch("Mute video while recording", "Keeps the video's own sound out of your take. Turn off if you wear headphones.", mute) {
                    mute = it
                    settings.muteWhileRecording = it
                }
                SettingSwitch("3-second countdown", "Count down before the video rolls.", countdown) {
                    countdown = it
                    settings.countdownSec = if (it) 3 else 0
                }
                SettingSwitch("Hear takes during playback", "Play your recordings on top of the video.", hearTakes) {
                    hearTakes = it
                    settings.playTakes = it
                }
                SettingSwitch("Raw microphone", "No automatic gain or noise suppression. Truer, but quieter.", raw) {
                    raw = it
                    settings.rawInput = it
                }
                SettingSwitch("Share as FLAC", FLAC_HELP, flac) {
                    flac = it
                    settings.shareAsFlac = it
                }
                Spacer(Modifier.height(12.dp))
                OutlinedTextField(
                    fpsText,
                    { fpsText = it },
                    label = { Text("Frame rate of this video (fps)") },
                    supportingText = { Text("Used for frame numbers and frame stepping.") },
                    singleLine = true,
                    isError = fpsValue == null,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
                    modifier = Modifier.fillMaxWidth(),
                )
                Spacer(Modifier.height(8.dp))
                OutlinedTextField(
                    offsetText,
                    { offsetText = it },
                    label = { Text("Nudge for new takes (ms)") },
                    supportingText = { Text("If every take lands a little late, enter a negative number.") },
                    singleLine = true,
                    isError = offsetValue == null,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Text),
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = {
            TextButton(enabled = fpsValue != null && offsetValue != null, onClick = {
                if (fpsValue != null && fpsValue != fps) onFps(fpsValue)
                if (offsetValue != null) settings.defaultOffsetMs = offsetValue
                onDismiss()
            }) { Text("Done") }
        },
    )
}

@Composable
fun SettingSwitch(title: String, detail: String, checked: Boolean, onChange: (Boolean) -> Unit) {
    Row(
        Modifier.fillMaxWidth().clickable { onChange(!checked) }.padding(vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f).padding(end = 12.dp)) {
            Text(title, style = MaterialTheme.typography.bodyLarge)
            Text(detail, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Switch(checked = checked, onCheckedChange = onChange)
    }
}
