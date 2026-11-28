@file:OptIn(ExperimentalMaterial3Api::class)

package com.foleyrec.app.ui

import androidx.compose.foundation.clickable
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
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.PrimaryTabRow
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.foleyrec.app.data.Project
import com.foleyrec.app.data.Settings
import com.foleyrec.app.util.Timecode

const val TAB_VIDEOS = 0
const val TAB_RECORDER = 1

/**
 * The app's front page: video projects on one tab, the plain sound recorder on the other.
 */
@Composable
fun HomeScreen(
    tab: Int,
    onTab: (Int) -> Unit,
    projects: ProjectListUi,
    recorder: RecorderViewModel,
    settings: Settings,
    onNewProject: () -> Unit,
    onOpen: (Project) -> Unit,
    onRename: (Project, String) -> Unit,
    onDelete: (Project) -> Unit,
    onProjectMessageShown: () -> Unit,
) {
    val recorderUi by recorder.ui.collectAsStateWithLifecycle()
    val snackbar = remember { SnackbarHostState() }
    var showSettings by remember { mutableStateOf(false) }

    LaunchedEffect(projects.message) {
        projects.message?.let {
            snackbar.showSnackbar(it)
            onProjectMessageShown()
        }
    }
    LaunchedEffect(recorderUi.message) {
        recorderUi.message?.let {
            snackbar.showSnackbar(it)
            recorder.messageShown()
        }
    }

    Scaffold(
        topBar = {
            Column {
                TopAppBar(
                    title = { Text("FoleyRec", fontWeight = FontWeight.SemiBold) },
                    actions = {
                        IconButton(onClick = { showSettings = true }, enabled = !recorderUi.recording) {
                            Icon(Icons.Default.Settings, contentDescription = "Settings")
                        }
                    },
                )
                PrimaryTabRow(selectedTabIndex = tab) {
                    // Switching away mid-recording saves what was captured (see RecorderContent).
                    val idle = MaterialTheme.colorScheme.onSurfaceVariant
                    Tab(selected = tab == TAB_VIDEOS, onClick = { onTab(TAB_VIDEOS) }, unselectedContentColor = idle, text = { Text("Video projects") })
                    Tab(selected = tab == TAB_RECORDER, onClick = { onTab(TAB_RECORDER) }, unselectedContentColor = idle, text = { Text("Sound recorder") })
                }
            }
        },
        snackbarHost = { SnackbarHost(snackbar) },
        floatingActionButton = {
            if (tab == TAB_VIDEOS && !projects.importing) {
                ExtendedFloatingActionButton(
                    onClick = onNewProject,
                    icon = { Icon(Icons.Default.Add, contentDescription = null) },
                    text = { Text("Load video") },
                )
            }
        },
    ) { padding ->
        if (tab == TAB_RECORDER) {
            RecorderContent(recorder, Modifier.padding(padding))
        } else {
            ProjectList(projects, onOpen, onRename, onDelete, Modifier.padding(padding))
        }
    }

    if (showSettings) AppSettingsDialog(settings) { showSettings = false }
}

@Composable
private fun ProjectList(
    ui: ProjectListUi,
    onOpen: (Project) -> Unit,
    onRename: (Project, String) -> Unit,
    onDelete: (Project) -> Unit,
    modifier: Modifier = Modifier,
) {
    var renaming by remember { mutableStateOf<Project?>(null) }
    var deleting by remember { mutableStateOf<Project?>(null) }

    Box(modifier.fillMaxSize()) {
        when {
            ui.importing -> Column(
                Modifier.align(Alignment.Center),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                CircularProgressIndicator()
                Spacer(Modifier.height(16.dp))
                Text("Opening video…", color = MaterialTheme.colorScheme.onSurfaceVariant)
            }

            ui.loaded && ui.projects.isEmpty() -> Column(
                Modifier.align(Alignment.Center).padding(horizontal = 40.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Text("No projects yet", style = MaterialTheme.typography.titleMedium)
                Spacer(Modifier.height(8.dp))
                Text(
                    "Load a video, scroll to the moment that needs a sound, and record it while the video plays.",
                    textAlign = TextAlign.Center,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }

            else -> LazyColumn(
                contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 96.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                items(ui.projects, key = { it.id }) { project ->
                    ProjectRow(
                        project = project,
                        onOpen = { onOpen(project) },
                        onRename = { renaming = project },
                        onDelete = { deleting = project },
                    )
                }
            }
        }
    }

    renaming?.let { project ->
        TextInputDialog(
            title = "Rename project",
            initial = project.name,
            confirmLabel = "Rename",
            onConfirm = {
                onRename(project, it)
                renaming = null
            },
            onDismiss = { renaming = null },
        )
    }

    deleting?.let { project ->
        val n = project.takes.size
        AlertDialog(
            onDismissRequest = { deleting = null },
            title = { Text("Delete “${project.name}”?") },
            text = {
                Text(
                    if (n == 0) "The project will be removed. Your video file is not touched."
                    else "This deletes $n recorded ${if (n == 1) "take" else "takes"}. Your video file is not touched.",
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    onDelete(project)
                    deleting = null
                }) { Text("Delete", color = MaterialTheme.colorScheme.error) }
            },
            dismissButton = { TextButton(onClick = { deleting = null }) { Text("Cancel") } },
        )
    }
}

@Composable
private fun ProjectRow(project: Project, onOpen: () -> Unit, onRename: () -> Unit, onDelete: () -> Unit) {
    var menu by remember { mutableStateOf(false) }
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainer,
        shape = RoundedCornerShape(14.dp),
        modifier = Modifier.fillMaxWidth().clickable(onClick = onOpen),
    ) {
        Row(Modifier.padding(start = 16.dp, top = 12.dp, bottom = 12.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(project.name, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Spacer(Modifier.height(2.dp))
                val n = project.takes.size
                Text(
                    "${if (n == 1) "1 take" else "$n takes"}  ·  ${Timecode.format(project.video.durationMs).substringBefore('.')}  ·  ${Timecode.formatFps(project.video.fps)} fps",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Spacer(Modifier.width(4.dp))
            Box {
                IconButton(onClick = { menu = true }) { Icon(Icons.Default.MoreVert, contentDescription = "Project options") }
                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    DropdownMenuItem(text = { Text("Rename") }, onClick = {
                        menu = false
                        onRename()
                    })
                    DropdownMenuItem(text = { Text("Delete") }, onClick = {
                        menu = false
                        onDelete()
                    })
                }
            }
        }
    }
}

/** Settings that are not about any one video: reachable from the front page. */
@Composable
private fun AppSettingsDialog(settings: Settings, onDismiss: () -> Unit) {
    var flac by remember { mutableStateOf(settings.shareAsFlac) }
    var raw by remember { mutableStateOf(settings.rawInput) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Settings") },
        text = {
            Column {
                SettingSwitch("Share as FLAC", FLAC_HELP, flac) {
                    flac = it
                    settings.shareAsFlac = it
                }
                SettingSwitch("Raw microphone", "No automatic gain or noise suppression. Truer, but quieter.", raw) {
                    raw = it
                    settings.rawInput = it
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text("Done") } },
    )
}

const val FLAC_HELP = "Send sounds as FLAC instead of WAV: about half the size, exactly the same audio."

@Composable
fun TextInputDialog(
    title: String,
    initial: String,
    confirmLabel: String,
    onConfirm: (String) -> Unit,
    onDismiss: () -> Unit,
) {
    var text by remember { mutableStateOf(initial) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(title) },
        text = { OutlinedTextField(value = text, onValueChange = { text = it }, singleLine = true, modifier = Modifier.fillMaxWidth()) },
        confirmButton = { TextButton(enabled = text.isNotBlank(), onClick = { onConfirm(text) }) { Text(confirmLabel) } },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}
