package com.foleyrec.app

import android.content.Intent
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.viewModels
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.foleyrec.app.ui.EditorScreen
import com.foleyrec.app.ui.EditorViewModel
import com.foleyrec.app.ui.FoleyTheme
import com.foleyrec.app.ui.HomeScreen
import com.foleyrec.app.ui.ProjectListViewModel
import com.foleyrec.app.ui.RecorderViewModel
import com.foleyrec.app.ui.TAB_VIDEOS

class MainActivity : ComponentActivity() {
    private val listVm: ProjectListViewModel by viewModels()
    private val editorVm: EditorViewModel by viewModels()
    private val recorderVm: RecorderViewModel by viewModels()

    /** A video handed to us by "Open with" / "Share", waiting for the UI to pick it up. */
    private var incomingVideo by mutableStateOf<Uri?>(null)

    override fun onCreate(savedInstanceState: Bundle?) {
        // The app is always dark, so the system bars always get light icons.
        val bars = SystemBarStyle.dark(Color.TRANSPARENT)
        enableEdgeToEdge(statusBarStyle = bars, navigationBarStyle = bars)
        super.onCreate(savedInstanceState)
        if (savedInstanceState == null) incomingVideo = videoFrom(intent)

        setContent {
            FoleyTheme {
                var openProjectId by rememberSaveable { mutableStateOf<String?>(null) }
                var homeTab by rememberSaveable { mutableStateOf(TAB_VIDEOS) }
                val listUi by listVm.ui.collectAsStateWithLifecycle()

                val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
                    if (uri != null) listVm.createFrom(uri) { openProjectId = it.id }
                }

                LaunchedEffect(incomingVideo) {
                    val uri = incomingVideo ?: return@LaunchedEffect
                    incomingVideo = null
                    editorVm.close()
                    openProjectId = null
                    homeTab = TAB_VIDEOS
                    listVm.createFrom(uri) { openProjectId = it.id }
                }

                val id = openProjectId
                if (id == null) {
                    HomeScreen(
                        tab = homeTab,
                        onTab = { homeTab = it },
                        projects = listUi,
                        recorder = recorderVm,
                        settings = recorderVm.settings,
                        onNewProject = { picker.launch(arrayOf("video/*")) },
                        onOpen = { openProjectId = it.id },
                        onRename = listVm::rename,
                        onDelete = listVm::delete,
                        onProjectMessageShown = listVm::messageShown,
                    )
                } else {
                    LaunchedEffect(id) { editorVm.open(id) }
                    EditorScreen(
                        vm = editorVm,
                        onBack = {
                            editorVm.close()
                            openProjectId = null
                            listVm.refresh()
                        },
                    )
                }
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        videoFrom(intent)?.let { incomingVideo = it }
    }

    private fun videoFrom(intent: Intent?): Uri? = when {
        // Reopened from Recents: Android replays the original intent, and that video was
        // already imported the first time.
        intent == null || intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0 -> null
        else -> sharedVideo(intent)
    }

    private fun sharedVideo(intent: Intent): Uri? = when (intent.action) {
        Intent.ACTION_VIEW -> intent.data
        Intent.ACTION_SEND ->
            if (Build.VERSION.SDK_INT >= 33) intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
            else @Suppress("DEPRECATION") intent.getParcelableExtra(Intent.EXTRA_STREAM)
        else -> null
    }
}
