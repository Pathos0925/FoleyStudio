package com.foleyrec.app.ui

import android.app.Application
import android.net.Uri
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.exoplayer.ExoPlayer
import com.foleyrec.app.audio.TakeRecorder
import com.foleyrec.app.audio.Wav
import com.foleyrec.app.data.Recording
import com.foleyrec.app.data.RecordingStore
import com.foleyrec.app.data.Settings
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

data class RecorderUi(
    val recordings: List<Recording> = emptyList(),
    val loaded: Boolean = false,
    val recording: Boolean = false,
    /** Between pressing stop and the file being on disk. */
    val saving: Boolean = false,
    /** The recording loaded in the player, playing or paused. */
    val playingId: String? = null,
    val isPlaying: Boolean = false,
    val message: String? = null,
)

/** The plain sound recorder: record, list, play back, rename, share, delete. */
class RecorderViewModel(app: Application) : AndroidViewModel(app) {
    private val store = RecordingStore(app)
    val settings = Settings(app)

    private val _ui = MutableStateFlow(RecorderUi())
    val ui: StateFlow<RecorderUi> = _ui.asStateFlow()

    /** Fast-changing numbers kept apart from [ui] so only the widgets showing them redraw. */
    private val _elapsedMs = MutableStateFlow(0L)
    val elapsedMs: StateFlow<Long> = _elapsedMs.asStateFlow()
    private val _level = MutableStateFlow(0f)
    val level: StateFlow<Float> = _level.asStateFlow()
    private val _playPositionMs = MutableStateFlow(0L)
    val playPositionMs: StateFlow<Long> = _playPositionMs.asStateFlow()

    private var recorder: TakeRecorder? = null
    private var pcmFile: File? = null
    private var meterJob: Job? = null

    private var player: ExoPlayer? = null
    private var playJob: Job? = null

    /** Disk work is queued on one thread so the list file is never written twice at once. */
    private val io = Dispatchers.IO.limitedParallelism(1)

    init {
        refresh()
    }

    private fun refresh() {
        viewModelScope.launch {
            val list = withContext(io) { store.list() }
            _ui.update { it.copy(recordings = list, loaded = true) }
        }
    }

    // ---------------------------------------------------------------- recording

    /** Caller must already hold RECORD_AUDIO. */
    fun startRecording() {
        if (_ui.value.recording || _ui.value.saving) return
        stopPlayback()
        val app = getApplication<Application>()
        val pcm = File(app.cacheDir, "recorder_${System.nanoTime()}.pcm")
        val rec = TakeRecorder(TakeRecorder.sourceFor(app, settings.rawInput))
        try {
            rec.start(pcm)
        } catch (e: Exception) {
            pcm.delete()
            say("Couldn't start the microphone: ${e.message}")
            return
        }
        recorder = rec
        pcmFile = pcm
        _elapsedMs.value = 0
        _ui.update { it.copy(recording = true) }
        meterJob = viewModelScope.launch {
            while (isActive) {
                _elapsedMs.value = rec.capturedFrames * 1000 / rec.sampleRate
                _level.value = rec.peak
                delay(33)
            }
        }
    }

    fun stopRecording() {
        val rec = recorder ?: return
        val pcm = pcmFile ?: return
        recorder = null
        pcmFile = null
        meterJob?.cancel()
        _level.value = 0f
        _ui.update { it.copy(recording = false, saving = true) }

        viewModelScope.launch {
            var problem: String? = null
            val saved: Recording? = try {
                withContext(io) {
                    rec.stop()
                    problem = rec.failure
                    val entry = store.newRecording(rec.sampleRate)
                    val frames = Wav.pcmToWav(pcm, store.file(entry), skipFrames = 0, sampleRate = rec.sampleRate)
                    if (frames < rec.sampleRate / 5) { // under 0.2 s: an accidental tap
                        store.file(entry).delete()
                        null
                    } else {
                        entry.copy(durationMs = frames * 1000 / rec.sampleRate).also { store.add(it) }
                    }
                }
            } catch (e: Exception) {
                problem = e.message ?: "Saving failed"
                null
            } finally {
                pcm.delete()
            }
            if (saved != null) {
                _ui.update { it.copy(recordings = listOf(saved) + it.recordings, saving = false) }
                if (problem != null) say("Recording was cut short: $problem")
            } else {
                _ui.update { it.copy(saving = false) }
                say(problem?.let { "Recording failed: $it" } ?: "Too short - nothing saved")
            }
        }
    }

    /** Leaving the recorder (other tab, app in the background): keep what was captured so far. */
    fun onLeave() {
        if (_ui.value.recording) stopRecording()
        stopPlayback()
    }

    // ---------------------------------------------------------------- playback

    fun togglePlay(recording: Recording) {
        if (_ui.value.recording || _ui.value.saving) return
        val current = player
        if (current != null && _ui.value.playingId == recording.id) {
            if (current.isPlaying) {
                current.pause()
            } else {
                if (current.playbackState == Player.STATE_ENDED) current.seekTo(0)
                current.play()
            }
            return
        }
        stopPlayback()
        val p = ExoPlayer.Builder(getApplication()).build()
        p.addListener(object : Player.Listener {
            override fun onIsPlayingChanged(isPlaying: Boolean) {
                _ui.update { it.copy(isPlaying = isPlaying) }
            }

            override fun onPlaybackStateChanged(state: Int) {
                // Finished: rewind and rest, ready to be played again.
                if (state == Player.STATE_ENDED) {
                    p.pause()
                    p.seekTo(0)
                    _playPositionMs.value = 0
                }
            }
        })
        p.setMediaItem(MediaItem.fromUri(Uri.fromFile(store.file(recording))))
        p.prepare()
        p.play()
        player = p
        _playPositionMs.value = 0
        _ui.update { it.copy(playingId = recording.id) }
        playJob = viewModelScope.launch {
            while (isActive) {
                if (p.isPlaying) _playPositionMs.value = p.currentPosition
                delay(33)
            }
        }
    }

    fun seekPlayback(ms: Long) {
        val p = player ?: return
        p.seekTo(ms.coerceAtLeast(0))
        _playPositionMs.value = ms.coerceAtLeast(0)
    }

    private fun stopPlayback() {
        playJob?.cancel()
        playJob = null
        player?.release()
        player = null
        _playPositionMs.value = 0
        _ui.update { it.copy(playingId = null, isPlaying = false) }
    }

    // ---------------------------------------------------------------- managing

    fun rename(recording: Recording, name: String) {
        if (name.isBlank()) return
        _ui.update { ui -> ui.copy(recordings = ui.recordings.map { if (it.id == recording.id) it.copy(name = name.trim()) else it }) }
        viewModelScope.launch(io) { runCatching { store.rename(recording.id, name) }.onFailure { say("Couldn't save the new name") } }
    }

    fun delete(recording: Recording) {
        if (_ui.value.playingId == recording.id) stopPlayback()
        _ui.update { ui -> ui.copy(recordings = ui.recordings.filterNot { it.id == recording.id }) }
        viewModelScope.launch(io) { runCatching { store.delete(recording) } }
    }

    /** A file ready to hand to another app, in the format chosen in Settings. Null on failure. */
    suspend fun shareable(recording: Recording): File? = try {
        withContext(io) { store.shareable(recording, flac = settings.shareAsFlac) }
    } catch (e: Exception) {
        say("Couldn't prepare the file: ${e.message}")
        null
    }

    fun say(text: String) = _ui.update { it.copy(message = text) }

    fun messageShown() = _ui.update { it.copy(message = null) }

    override fun onCleared() {
        recorder?.let { rec ->
            // The view model's scope is already cancelled here; just make sure the mic is closed.
            Thread { rec.stop() }.start()
        }
        player?.release()
    }
}
