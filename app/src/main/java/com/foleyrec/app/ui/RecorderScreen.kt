package com.foleyrec.app.ui

import android.Manifest
import android.content.ClipData
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Share
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.foleyrec.app.data.Recording
import com.foleyrec.app.util.Timecode
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import java.util.Locale

/** The plain recorder tab: a list of sounds above a record button. */
@Composable
fun RecorderContent(vm: RecorderViewModel, modifier: Modifier = Modifier) {
    val ui by vm.ui.collectAsStateWithLifecycle()
    val context = LocalContext.current
    val scope = rememberCoroutineScope()

    var renaming by remember { mutableStateOf<Recording?>(null) }
    var deleting by remember { mutableStateOf<Recording?>(null) }
    var pendingSave by remember { mutableStateOf<File?>(null) }

    // Like the editor: awake while recording, and the mic never stays open unseen.
    val view = LocalView.current
    DisposableEffect(ui.recording) {
        view.keepScreenOn = ui.recording
        onDispose { view.keepScreenOn = false }
    }
    LifecycleEventEffect(Lifecycle.Event.ON_STOP) { vm.onLeave() }
    DisposableEffect(Unit) { onDispose { vm.onLeave() } } // switched to the other tab

    val micPermission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) vm.startRecording() else vm.say("FoleyRec needs the microphone to record sounds")
    }
    val saveAs = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("*/*")) { dest ->
        val file = pendingSave
        pendingSave = null
        if (dest != null && file != null) {
            scope.launch {
                val ok = withContext(Dispatchers.IO) {
                    try {
                        context.contentResolver.openOutputStream(dest)?.use { out -> file.inputStream().use { it.copyTo(out) } } != null
                    } catch (_: Exception) {
                        false
                    }
                }
                vm.say(if (ok) "Saved" else "Couldn't save the file")
            }
        }
    }

    Column(modifier.fillMaxSize()) {
        Box(Modifier.weight(1f).fillMaxWidth()) {
            if (ui.loaded && ui.recordings.isEmpty()) {
                Column(Modifier.align(Alignment.Center).padding(horizontal = 40.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                    Text("No sounds yet", style = MaterialTheme.typography.titleMedium)
                    Spacer(Modifier.height(8.dp))
                    Text(
                        "Press the red button to record a sound on its own, with no video.",
                        textAlign = TextAlign.Center,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            } else {
                LazyColumn(
                    contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 12.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    items(ui.recordings, key = { it.id }) { recording ->
                        RecordingRow(
                            recording = recording,
                            loaded = ui.playingId == recording.id,
                            playing = ui.playingId == recording.id && ui.isPlaying,
                            enabled = !ui.recording && !ui.saving,
                            vm = vm,
                            onShare = { scope.launch { vm.shareable(recording)?.let { shareAudio(context, it) } } },
                            onSave = {
                                scope.launch {
                                    vm.shareable(recording)?.let {
                                        pendingSave = it
                                        saveAs.launch(it.name)
                                    }
                                }
                            },
                            onRename = { renaming = recording },
                            onDelete = { deleting = recording },
                        )
                    }
                }
            }
        }

        HorizontalDivider()
        RecordPanel(vm, ui) {
            when {
                ui.recording -> vm.stopRecording()
                ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED -> vm.startRecording()
                else -> micPermission.launch(Manifest.permission.RECORD_AUDIO)
            }
        }
    }

    renaming?.let { recording ->
        TextInputDialog(
            title = "Rename sound",
            initial = recording.name,
            confirmLabel = "Rename",
            onConfirm = {
                vm.rename(recording, it)
                renaming = null
            },
            onDismiss = { renaming = null },
        )
    }

    deleting?.let { recording ->
        AlertDialog(
            onDismissRequest = { deleting = null },
            title = { Text("Delete “${recording.name}”?") },
            text = { Text("The recording will be permanently removed.") },
            confirmButton = {
                TextButton(onClick = {
                    vm.delete(recording)
                    deleting = null
                }) { Text("Delete", color = MaterialTheme.colorScheme.error) }
            },
            dismissButton = { TextButton(onClick = { deleting = null }) { Text("Cancel") } },
        )
    }
}

@Composable
private fun RecordPanel(vm: RecorderViewModel, ui: RecorderUi, onRecord: () -> Unit) {
    Column(Modifier.fillMaxWidth().padding(vertical = 14.dp), horizontalAlignment = Alignment.CenterHorizontally) {
        if (ui.recording) {
            val elapsed by vm.elapsedMs.collectAsStateWithLifecycle()
            val level by vm.level.collectAsStateWithLifecycle()
            Text(
                String.format(Locale.US, "%d:%04.1f", elapsed / 60_000, (elapsed % 60_000) / 1000.0),
                fontFamily = FontFamily.Monospace,
                fontSize = 34.sp,
                fontWeight = FontWeight.Medium,
            )
            Spacer(Modifier.height(8.dp))
            val track = MaterialTheme.colorScheme.surfaceContainerHigh
            Canvas(Modifier.fillMaxWidth().padding(horizontal = 48.dp).height(8.dp).semantics { contentDescription = "Microphone level" }) {
                val radius = CornerRadius(size.height / 2)
                drawRoundRect(track, cornerRadius = radius)
                // Square-root scale: quiet sounds still move the bar visibly.
                val shown = kotlin.math.sqrt(level.coerceIn(0f, 1f))
                drawRoundRect(if (level > 0.97f) RecRed else TakeTeal, size = Size(size.width * shown, size.height), cornerRadius = radius)
            }
            Spacer(Modifier.height(14.dp))
        }
        RecordButton(active = ui.recording, enabled = !ui.saving, onClick = onRecord)
        Spacer(Modifier.height(6.dp))
        Text(
            when {
                ui.recording -> "Recording. Tap to stop"
                ui.saving -> "Saving…"
                else -> "Record a sound"
            },
            style = MaterialTheme.typography.labelLarge,
            color = if (ui.recording) RecRed else MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@Composable
private fun RecordingRow(
    recording: Recording,
    loaded: Boolean,
    playing: Boolean,
    enabled: Boolean,
    vm: RecorderViewModel,
    onShare: () -> Unit,
    onSave: () -> Unit,
    onRename: () -> Unit,
    onDelete: () -> Unit,
) {
    var menu by remember { mutableStateOf(false) }
    Surface(color = MaterialTheme.colorScheme.surfaceContainer, shape = RoundedCornerShape(14.dp), modifier = Modifier.fillMaxWidth()) {
        Column {
            Row(Modifier.padding(start = 4.dp, end = 2.dp, top = 6.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                IconButton(onClick = { vm.togglePlay(recording) }, enabled = enabled) {
                    if (playing) Icon(AppIcons.Pause, contentDescription = "Pause ${recording.name}", tint = TakeTeal)
                    else Icon(Icons.Default.PlayArrow, contentDescription = "Play ${recording.name}", tint = TakeTeal)
                }
                Column(Modifier.weight(1f)) {
                    Text(recording.name, style = MaterialTheme.typography.bodyLarge, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(
                        "${Timecode.format(recording.durationMs).substringBeforeLast('.')}  ·  ${whenRecorded(recording.createdAt)}",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                IconButton(onClick = onShare, enabled = enabled) { Icon(Icons.Default.Share, contentDescription = "Share ${recording.name}") }
                Box {
                    IconButton(onClick = { menu = true }, enabled = enabled) {
                        Icon(Icons.Default.MoreVert, contentDescription = "More for ${recording.name}")
                    }
                    DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                        DropdownMenuItem(text = { Text("Save to…") }, onClick = {
                            menu = false
                            onSave()
                        })
                        DropdownMenuItem(
                            text = { Text("Rename") },
                            leadingIcon = { Icon(Icons.Default.Edit, contentDescription = null) },
                            onClick = {
                                menu = false
                                onRename()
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
            // The sound in the player gets a scrub bar.
            if (loaded && recording.durationMs > 0) {
                val position by vm.playPositionMs.collectAsStateWithLifecycle()
                Slider(
                    value = (position.toFloat() / recording.durationMs).coerceIn(0f, 1f),
                    onValueChange = { vm.seekPlayback((it * recording.durationMs).toLong()) },
                    modifier = Modifier.padding(horizontal = 14.dp).height(28.dp).semantics { contentDescription = "Position in ${recording.name}" },
                )
                Spacer(Modifier.height(6.dp))
            }
        }
    }
}

private val whenFormat: DateTimeFormatter = DateTimeFormatter.ofLocalizedDateTime(FormatStyle.MEDIUM, FormatStyle.SHORT)

private fun whenRecorded(iso: String): String = try {
    whenFormat.format(Instant.parse(iso).atZone(ZoneId.systemDefault()))
} catch (_: Exception) {
    ""
}

/** Hands an audio file (already in the shareable cache folder) to another app. */
fun shareAudio(context: Context, file: File) {
    val uri = FileProvider.getUriForFile(context, "${context.packageName}.files", file)
    val send = Intent(Intent.ACTION_SEND).apply {
        type = if (file.extension.equals("flac", ignoreCase = true)) "audio/flac" else "audio/x-wav"
        putExtra(Intent.EXTRA_STREAM, uri)
        clipData = ClipData.newRawUri(file.name, uri)
        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    }
    context.startActivity(Intent.createChooser(send, "Share sound"))
}
