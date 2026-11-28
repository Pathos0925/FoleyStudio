package com.foleyrec.app.ui

import android.app.Application
import android.net.Uri
import android.os.SystemClock
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.VideoSize
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.SeekParameters
import com.foleyrec.app.audio.TakeMixer
import com.foleyrec.app.audio.TakeRecorder
import com.foleyrec.app.audio.Wav
import com.foleyrec.app.data.Project
import com.foleyrec.app.data.ProjectStore
import com.foleyrec.app.data.Settings
import com.foleyrec.app.data.Take
import com.foleyrec.app.util.Timecode
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File

sealed interface RecState {
    data object Idle : RecState
    data class Countdown(val secondsLeft: Int) : RecState

    /** Mic is open, waiting for the first video frame to move. */
    data object Starting : RecState
    data class Recording(val startMs: Long) : RecState
    data object Saving : RecState
}

data class EditorUi(
    val project: Project? = null,
    val durationMs: Long = 0,
    val isPlaying: Boolean = false,
    val rec: RecState = RecState.Idle,
    val aspect: Float = 16f / 9f,
    /** Non-null when the video cannot be played (moved, deleted, unsupported). */
    val videoError: String? = null,
    /** One-shot text for a snackbar. */
    val message: String? = null,
    /** When set, only this take is heard on playback. Not saved: it is a listening aid. */
    val soloTakeId: String? = null,
)

/**
 * Owns the player, the recorder and the open project.
 *
 * Recording sequence (the part that makes timestamps trustworthy):
 *  1. park the player at the chosen spot, open the microphone and start capturing,
 *  2. tell the player to play,
 *  3. the instant it reports that playback is actually advancing, mark the recorder and note
 *     the video position -> that pair is the take's sync point,
 *  4. on stop, trim everything captured before the mark and write the WAV.
 */
@androidx.annotation.OptIn(UnstableApi::class)
class EditorViewModel(app: Application) : AndroidViewModel(app) {
    private val store = ProjectStore(app)
    val settings = Settings(app)

    private val _ui = MutableStateFlow(EditorUi())
    val ui: StateFlow<EditorUi> = _ui.asStateFlow()

    private val _positionMs = MutableStateFlow(0L)
    val positionMs: StateFlow<Long> = _positionMs.asStateFlow()

    private val _level = MutableStateFlow(0f)
    val level: StateFlow<Float> = _level.asStateFlow()

    var player: ExoPlayer? by mutableStateOf(null)
        private set

    private var mixer: TakeMixer? = null
    private var tickJob: Job? = null

    private var recorder: TakeRecorder? = null
    private var recJob: Job? = null
    private var pcmFile: File? = null
    private var awaitingFirstFrame = false
    private var volumeBeforeRec = 1f
    private val syncSamples = ArrayList<Long>()
    private var syncRefined = false

    /** Project writes are queued on one thread so quick successive edits land in order. */
    private val saveDispatcher = Dispatchers.IO.limitedParallelism(1)

    /** While previewing a single take: where to stop and where to return to. */
    private var previewEndMs: Long? = null
    private var previewReturnMs = 0L
    private var previewTakeId: String? = null

    // Last position read from the player and when, for drawing a smooth playhead between ticks.
    private var anchorPosMs = 0L
    private var anchorNanos = 0L
    private var anchorRolling = false
    private var scrubbing = false
    private var lastScrubSeekAt = 0L
    private var relinking = false

    private val fps: Double get() = _ui.value.project?.video?.fps ?: 24.0

    // ---------------------------------------------------------------- open / close

    fun open(projectId: String) {
        if (_ui.value.project?.id == projectId && player != null) return
        close()
        val project = store.load(projectId)
        if (project == null) {
            _ui.value = EditorUi(message = "Project not found")
            return
        }
        val v = project.video
        _ui.value = EditorUi(
            project = project,
            durationMs = v.durationMs,
            aspect = if (v.width > 0 && v.height > 0) v.width.toFloat() / v.height else 16f / 9f,
        )
        _positionMs.value = 0
        mixer = TakeMixer(getApplication())
        startPlayer(v.deviceUri)
        startTicker()
    }

    /** ~60 Hz heartbeat: publishes the playhead, drives take playback and sync refinement. */
    private fun startTicker() {
        if (tickJob?.isActive == true || player == null) return
        tickJob = viewModelScope.launch {
            while (isActive) {
                tick()
                delay(16)
            }
        }
    }

    fun onForeground() = startTicker()

    fun close() {
        abortRecording()
        tickJob?.cancel()
        tickJob = null
        mixer?.release()
        mixer = null
        player?.release()
        player = null
        previewEndMs = null
        _ui.value = EditorUi()
        _positionMs.value = 0
    }

    override fun onCleared() = close()

    /** App left the foreground: never keep the mic open or the video running unseen. */
    fun onBackground() {
        when (_ui.value.rec) {
            is RecState.Recording -> finishRecording()
            is RecState.Countdown, RecState.Starting -> abortRecording()
            else -> pause()
        }
        // Nothing is moving while we are hidden (a take being saved finishes on its own).
        tickJob?.cancel()
        tickJob = null
    }

    private fun startPlayer(uri: String) {
        cancelScrub()
        player?.release()
        val p = ExoPlayer.Builder(getApplication()).build()
        p.setSeekParameters(SeekParameters.EXACT)
        p.addListener(listener)
        p.setMediaItem(MediaItem.fromUri(uri))
        p.prepare()
        player = p
    }

    private val listener = object : Player.Listener {
        override fun onIsPlayingChanged(isPlaying: Boolean) {
            _ui.update { it.copy(isPlaying = isPlaying) }
            if (isPlaying && awaitingFirstFrame) {
                awaitingFirstFrame = false
                recorder?.mark()
                val start = player?.currentPosition ?: 0
                _ui.update { it.copy(rec = RecState.Recording(start)) }
            }
        }

        override fun onPlaybackStateChanged(state: Int) {
            val p = player ?: return
            if (state == Player.STATE_READY && p.duration != C.TIME_UNSET) {
                _ui.update { it.copy(durationMs = p.duration, videoError = null) }
            }
            if (state == Player.STATE_ENDED) {
                if (_ui.value.rec is RecState.Recording) finishRecording() else mixer?.pauseAll()
            }
        }

        override fun onVideoSizeChanged(size: VideoSize) {
            if (size.width > 0 && size.height > 0) {
                _ui.update { it.copy(aspect = size.width * size.pixelWidthHeightRatio / size.height) }
            }
        }

        override fun onPlayerError(error: PlaybackException) {
            if (_ui.value.rec != RecState.Idle) abortRecording()
            _ui.update { it.copy(videoError = "Can't play this video. It may have been moved or deleted.") }
        }
    }

    private fun tick() {
        val p = player ?: return
        val now = System.nanoTime()
        val pos = p.currentPosition.coerceAtLeast(0)
        _positionMs.value = pos
        _level.value = recorder?.peak ?: 0f
        anchorPosMs = pos
        anchorNanos = now
        anchorRolling = p.isPlaying

        // Sync refinement: once the video is steadily rolling, each (clock, position) pair says
        // when the start position was really on screen. The median of a few is handed to the
        // recorder in place of the coarse "play accepted" instant.
        val rec = _ui.value.rec
        if (rec is RecState.Recording && !syncRefined && p.isPlaying) {
            val advancedMs = pos - rec.startMs
            if (advancedMs >= 200) {
                syncSamples += now - advancedMs * 1_000_000L
                if (syncSamples.size >= 15) {
                    // A position read can be a few ms stale but never ahead of the real clock,
                    // so the truth is at the early edge; take the second-earliest to shrug off
                    // one outlier.
                    syncSamples.sort()
                    recorder?.refineMark(syncSamples[1])
                    syncRefined = true
                }
            }
        }

        val project = _ui.value.project ?: return
        val end = previewEndMs
        if (end != null && _ui.value.rec == RecState.Idle && (pos >= end || p.playbackState == Player.STATE_ENDED)) {
            previewEndMs = null
            p.pause()
            mixer?.pauseAll()
            p.seekTo(previewReturnMs)
            return
        }

        // Takes near the playhead are kept cued even while parked, so they start in step with
        // the video the moment it rolls.
        val hearTakes = (settings.playTakes || end != null) && _ui.value.rec == RecState.Idle && !scrubbing
        if (hearTakes) {
            mixer?.update(pos, p.isPlaying, audibleTakes(project, end != null)) { store.takeFile(project.id, it) }
        } else {
            mixer?.pauseAll()
        }
    }

    /**
     * Takes heard on playback: the solo take if one is set, otherwise everything not muted.
     * A take being previewed with its own play button is always heard.
     */
    private fun audibleTakes(project: Project, previewing: Boolean): List<Take> {
        val solo = _ui.value.soloTakeId
        val preview = if (previewing) previewTakeId else null
        return project.takes.filter { it.id == preview || if (solo != null) it.id == solo else !it.muted }
    }

    /**
     * Playhead for drawing at display-frame time [frameNanos] (a `System.nanoTime()` value).
     * While the video rolls this runs ahead of the last tick, and a little further to cover the
     * time a drawn frame takes to reach the screen, so moving cue markers line up with the
     * picture instead of trailing it.
     */
    fun playheadAt(frameNanos: Long): Long {
        if (!anchorRolling) return _positionMs.value
        val ahead = (frameNanos - anchorNanos) / 1_000_000 + DISPLAY_LEAD_MS
        return (anchorPosMs + ahead.coerceIn(0L, 250L)).coerceAtMost(_ui.value.durationMs)
    }

    // ---------------------------------------------------------------- transport

    private val busy: Boolean get() = _ui.value.rec != RecState.Idle

    fun togglePlay() {
        val p = player ?: return
        if (busy) return
        cancelScrub()
        if (p.playWhenReady && p.playbackState != Player.STATE_ENDED) {
            pause()
        } else {
            previewEndMs = null
            if (p.playbackState == Player.STATE_ENDED) p.seekTo(0)
            p.play()
        }
    }

    /** Pauses and parks exactly on the frame that is on screen, so the label matches the picture. */
    private fun pause() {
        val p = player ?: return
        previewEndMs = null
        if (!p.playWhenReady) return
        p.pause()
        mixer?.pauseAll()
        seekToFrame(Timecode.frameDuringPlayback(p.currentPosition, fps))
    }

    fun stepFrames(delta: Int) {
        val p = player ?: return
        if (busy) return
        cancelScrub()
        // Rolling: the frame on screen is the one being passed through. Parked: the one parked on.
        val current =
            if (p.isPlaying) Timecode.frameDuringPlayback(p.currentPosition, fps)
            else Timecode.frameAt(p.currentPosition, fps)
        if (p.playWhenReady) p.pause()
        previewEndMs = null
        seekToFrame(current + delta)
    }

    fun stepMs(deltaMs: Long) {
        val p = player ?: return
        if (busy) return
        cancelScrub()
        previewEndMs = null
        val target = (p.currentPosition + deltaMs).coerceIn(0, maxPosition())
        if (p.isPlaying) {
            p.seekTo(target) // keep rolling from the new spot
        } else {
            if (p.playWhenReady) p.pause() // e.g. sitting at the end of the video
            seekToFrame(Timecode.frameAt(target, fps))
        }
    }

    /** Called continuously while the timeline is dragged. */
    fun scrubTo(ms: Long) {
        val p = player ?: return
        if (busy) return
        if (!scrubbing) {
            scrubbing = true
            previewEndMs = null
            p.pause()
            mixer?.pauseAll()
            // Media3's scrubbing mode keeps the decoder warm between seeks so the picture can
            // follow a finger; the exact frame is restored when the drag ends.
            p.setScrubbingModeEnabled(true)
        }
        val target = ms.coerceIn(0, maxPosition())
        _positionMs.value = target
        // Touch events can still arrive faster than the display refreshes.
        val now = SystemClock.uptimeMillis()
        if (now - lastScrubSeekAt >= SCRUB_SEEK_INTERVAL_MS) {
            lastScrubSeekAt = now
            p.seekTo(target)
        }
    }

    /** The drag ended (finger lifted, or the gesture was cut off): park on the exact frame. */
    fun scrubFinished(ms: Long) {
        if (!scrubbing) return
        cancelScrub()
        if (!busy) seekToFrame(Timecode.frameAt(ms.coerceIn(0, maxPosition()), fps))
    }

    /**
     * Leaves scrubbing mode without seeking. Every other way of moving the video calls this
     * first: a player left in scrubbing mode refuses to play.
     */
    private fun cancelScrub() {
        if (!scrubbing) return
        scrubbing = false
        lastScrubSeekAt = 0
        player?.setScrubbingModeEnabled(false)
    }

    fun seekToTake(take: Take) {
        val p = player ?: return
        if (busy) return
        cancelScrub()
        if (p.playWhenReady) p.pause()
        previewEndMs = null
        seekExact(take.placedStartMs)
    }

    /** Plays the video across one take (with all takes audible) and returns to its start. */
    fun previewTake(take: Take) {
        val p = player ?: return
        if (busy) return
        cancelScrub()
        val start = take.placedStartMs.coerceIn(0, maxPosition())
        previewTakeId = take.id
        previewReturnMs = start
        previewEndMs = take.placedEndMs + 150
        p.seekTo(start)
        _positionMs.value = start
        p.play()
    }

    /**
     * The video got a new surface (rotation, coming back from the background). The player
     * paints a fresh surface with the *next* frame it has decoded, which is one past the frame
     * we are parked on, and it ignores a seek to the position it is already at - so step a
     * millisecond away and back to have the right frame drawn. (Verified on a Pixel 6a.)
     */
    fun onSurfaceReady() {
        val p = player ?: return
        if (p.playWhenReady || busy || scrubbing) return
        val pos = p.currentPosition.coerceIn(0, maxPosition())
        p.seekTo(if (pos > 0) pos - 1 else 1)
        p.seekTo(pos)
    }

    private fun seekToFrame(frame: Int) {
        val last = Timecode.frameDuringPlayback(maxPosition(), fps)
        seekExact(Timecode.msOfFrame(frame.coerceIn(0, last), fps))
    }

    private fun seekExact(ms: Long) {
        val target = ms.coerceIn(0, maxPosition())
        player?.seekTo(target)
        _positionMs.value = target
    }

    private fun maxPosition(): Long = (_ui.value.durationMs - 1).coerceAtLeast(0)

    // ---------------------------------------------------------------- recording

    /** Caller must already hold RECORD_AUDIO. */
    fun startRecording() {
        val p = player ?: return
        if (busy || _ui.value.project == null) return
        if (_ui.value.videoError != null) {
            say("Relink the video before recording")
            return
        }
        if (relinking) {
            say("Still opening the video")
            return
        }
        cancelScrub()
        if (p.playWhenReady) pause()
        previewEndMs = null
        mixer?.pauseAll()
        if (p.playbackState == Player.STATE_ENDED || p.currentPosition >= _ui.value.durationMs - 100) {
            say("You're at the end of the video. Scroll back to record")
            return
        }

        recJob = viewModelScope.launch {
            for (n in settings.countdownSec downTo 1) {
                _ui.update { it.copy(rec = RecState.Countdown(n)) }
                delay(1000)
            }
            _ui.update { it.copy(rec = RecState.Starting) }

            val app = getApplication<Application>()
            val pcm = File(app.cacheDir, "capture_${System.nanoTime()}.pcm")
            val rec = TakeRecorder(TakeRecorder.sourceFor(app, settings.rawInput))
            try {
                rec.start(pcm)
            } catch (e: Exception) {
                pcm.delete()
                _ui.update { it.copy(rec = RecState.Idle) }
                say("Couldn't start the microphone: ${e.message}")
                return@launch
            }
            recorder = rec
            pcmFile = pcm

            volumeBeforeRec = p.volume
            if (settings.muteWhileRecording) p.volume = 0f
            syncSamples.clear()
            syncRefined = false
            awaitingFirstFrame = true
            p.play()

            delay(4000)
            if (awaitingFirstFrame) {
                abortRecording()
                say("The video didn't start playing")
            }
        }
    }

    /** Record button pressed while not idle: stop and keep the take, or cancel a countdown. */
    fun stopRecording() {
        when (_ui.value.rec) {
            is RecState.Recording -> finishRecording()
            is RecState.Countdown, RecState.Starting -> abortRecording()
            else -> {}
        }
    }

    private fun finishRecording() {
        val state = _ui.value.rec as? RecState.Recording ?: return
        val p = player ?: return
        val rec = recorder ?: return
        val pcm = pcmFile ?: return
        recJob?.cancel()
        recorder = null
        pcmFile = null
        p.pause()
        p.volume = volumeBeforeRec
        _ui.update { it.copy(rec = RecState.Saving) }

        viewModelScope.launch {
            val project = _ui.value.project
            var problem: String? = null
            val take: Take? = try {
                withContext(Dispatchers.IO) {
                    val result = rec.stop()
                    problem = rec.failure
                    if (project == null || result.markFrame < 0) return@withContext null
                    val (relPath, wav) = store.nextTakeFile(project)
                    val frames = Wav.pcmToWav(pcm, wav, result.markFrame, rec.sampleRate)
                    if (frames < rec.sampleRate / 10) { // under 0.1 s: an accidental double-tap
                        wav.delete()
                        return@withContext null
                    }
                    val number = relPath.filter { it.isDigit() }.toIntOrNull() ?: (project.takes.size + 1)
                    Take(
                        id = ProjectStore.newId(),
                        name = "Take $number",
                        file = relPath,
                        startMs = state.startMs,
                        startFrame = Timecode.nearestFrame(state.startMs, project.video.fps),
                        durationMs = frames * 1000 / rec.sampleRate,
                        offsetMs = settings.defaultOffsetMs,
                        sampleRate = rec.sampleRate,
                        createdAt = ProjectStore.now(),
                        // Recorded while following one cue group: it belongs to that group.
                        group = project.cueGroups.firstOrNull { it.id == project.cueView }?.id.orEmpty(),
                    )
                }
            } catch (e: Exception) {
                problem = e.message ?: "Saving failed"
                null
            } finally {
                pcm.delete()
            }

            if (take != null && project != null) {
                val updated = project.copy(takes = (project.takes + take).sortedBy { it.startMs })
                _ui.update { it.copy(project = updated) }
                val saved = withContext(saveDispatcher) { trySave(updated) }
                when {
                    !saved -> say(SAVE_FAILED)
                    problem != null -> say("Recording was cut short: $problem")
                }
            } else {
                say(problem?.let { "Recording failed: $it" } ?: "Too short - nothing saved")
            }
            // Back to where the take began, ready to review it or go again.
            seekExact(state.startMs)
            _ui.update { it.copy(rec = RecState.Idle) }
        }
    }

    private fun abortRecording() {
        recJob?.cancel()
        recJob = null
        awaitingFirstFrame = false
        val rec = recorder
        val pcm = pcmFile
        recorder = null
        pcmFile = null
        val p = player
        if (rec != null && p != null) {
            p.pause()
            p.volume = volumeBeforeRec
        }
        if (rec != null) {
            viewModelScope.launch(Dispatchers.IO) {
                rec.stop()
                pcm?.delete()
            }
        }
        if (_ui.value.rec != RecState.Saving) _ui.update { it.copy(rec = RecState.Idle) }
    }

    // ---------------------------------------------------------------- project edits

    fun updateTake(takeId: String, name: String, notes: String, offsetMs: Int, group: String) {
        mutateProject { p ->
            p.copy(takes = p.takes.map {
                if (it.id == takeId) it.copy(name = name.trim().ifBlank { it.name }, notes = notes.trim(), offsetMs = offsetMs, group = group) else it
            })
        }
    }

    fun toggleMute(take: Take) {
        mutateProject { p -> p.copy(takes = p.takes.map { if (it.id == take.id) it.copy(muted = !it.muted) else it }) }
    }

    /** Solo is exclusive: soloing a take un-solos any other; tapping it again returns to the mix. */
    fun toggleSolo(take: Take) {
        _ui.update { it.copy(soloTakeId = if (it.soloTakeId == take.id) null else take.id) }
    }

    // ---------------------------------------------------------------- cues

    fun importCues(uri: Uri) {
        val project = _ui.value.project ?: return
        if (busy) return
        viewModelScope.launch {
            try {
                val file = store.readCues(uri)
                val count = file.groups.sumOf { it.cues.size }
                if (count == 0) {
                    say("That cue file has no cues in it")
                    return@launch
                }
                if (_ui.value.project?.id != project.id) return@launch
                mutateProject { it.copy(cueGroups = file.groups, cueView = Project.CUES_ALL) }

                val groups = file.groups.size
                val summary = "Imported $count ${if (count == 1) "cue" else "cues"} in $groups ${if (groups == 1) "group" else "groups"}"
                val length = _ui.value.durationMs
                val latest = file.groups.flatMap { it.cues }.maxOf { it.timeMs }
                val fileLength = file.video?.durationMs ?: 0
                val mismatch = latest > length + 250 || (fileLength > 0 && kotlin.math.abs(fileLength - length) > 500)
                say(if (mismatch) "$summary. They look like they were made for a different video" else summary)
            } catch (e: Exception) {
                say(e.message ?: "Couldn't read that file")
            }
        }
    }

    fun removeCues() = mutateProject { it.copy(cueGroups = emptyList(), cueView = Project.CUES_ALL) }

    fun setCueView(view: String) = mutateProject { it.copy(cueView = view) }

    /**
     * Parks a little *before* the next (or previous) cue, so pressing record or play from
     * there gives time to get ready and watch it approach.
     */
    fun jumpToCue(forward: Boolean) {
        val p = player ?: return
        val project = _ui.value.project ?: return
        if (busy) return
        // Where the video would be parked for each cue: its lead-in point, on a whole frame.
        val parkFrames = project.visibleCues()
            .map { Timecode.frameAt((it.timeMs - CUE_LEAD_IN_MS).coerceAtLeast(0), fps) }
            .distinct()
        val here = if (p.isPlaying) Timecode.frameDuringPlayback(p.currentPosition, fps) else Timecode.frameAt(p.currentPosition, fps)
        val target = if (forward) parkFrames.firstOrNull { it > here } else parkFrames.lastOrNull { it < here }
        if (target == null) {
            say(if (forward) "No more cues after this" else "No cues before this")
            return
        }
        cancelScrub()
        if (p.playWhenReady) p.pause()
        previewEndMs = null
        seekToFrame(target)
    }

    fun deleteTake(take: Take) {
        val project = _ui.value.project ?: return
        if (_ui.value.soloTakeId == take.id) _ui.update { it.copy(soloTakeId = null) }
        mixer?.forget(take.id)
        mutateProject { p -> p.copy(takes = p.takes.filterNot { it.id == take.id }) }
        viewModelScope.launch(Dispatchers.IO) { store.takeFile(project.id, take).delete() }
    }

    fun renameProject(name: String) {
        if (name.isBlank()) return
        mutateProject { it.copy(name = name.trim()) }
    }

    /** Changing fps re-labels frames; each take's time on the video is unchanged. */
    fun setFps(newFps: Double) {
        if (newFps !in 1.0..480.0) return
        mutateProject { p ->
            p.copy(
                video = p.video.copy(fps = newFps),
                takes = p.takes.map { it.copy(startFrame = Timecode.nearestFrame(it.startMs, newFps)) },
            )
        }
    }

    fun relinkVideo(uri: Uri) {
        val project = _ui.value.project ?: return
        if (busy || relinking) return
        relinking = true
        viewModelScope.launch {
            try {
                // Probing (and possibly copying) the file takes a while and takes can be edited
                // meanwhile, so only the video part is swapped into whatever the project is by then.
                val video = store.relinkVideo(project, uri)
                if (_ui.value.project?.id != project.id) return@launch
                mutateProject { it.copy(video = video.copy(fps = it.video.fps)) }
                _ui.update { it.copy(durationMs = video.durationMs, videoError = null) }
                startPlayer(video.deviceUri)
            } catch (e: Exception) {
                say("Couldn't open that video: ${e.message}")
            } finally {
                relinking = false
            }
        }
    }

    suspend fun exportZip(): File? {
        val project = _ui.value.project ?: return null
        if (project.takes.isEmpty()) {
            say("Record something first - there are no takes to export")
            return null
        }
        return try {
            store.exportZip(project, flac = settings.shareAsFlac)
        } catch (e: Exception) {
            say("Export failed: ${e.message}")
            null
        }
    }

    private fun mutateProject(change: (Project) -> Project) {
        val current = _ui.value.project ?: return
        val updated = change(current)
        _ui.update { it.copy(project = updated) }
        viewModelScope.launch(saveDispatcher) {
            if (!trySave(updated)) say(SAVE_FAILED)
        }
    }

    private fun trySave(project: Project): Boolean = try {
        store.save(project)
        true
    } catch (_: Exception) {
        false
    }

    fun say(text: String) = _ui.update { it.copy(message = text) }

    fun messageShown() = _ui.update { it.copy(message = null) }

    private companion object {
        const val SCRUB_SEEK_INTERVAL_MS = 16L

        /** How far before a cue the cue-jump buttons park the video. */
        const val CUE_LEAD_IN_MS = 2000L

        /**
         * Time between Compose starting a frame and that frame being on the glass: about two
         * refreshes at 60 Hz. An estimate - screenshots cannot settle it to better than a few
         * tens of ms, and human anticipation is no finer than that.
         */
        const val DISPLAY_LEAD_MS = 35L
        const val SAVE_FAILED = "Couldn't save the project. Is the phone's storage full?"
    }
}
