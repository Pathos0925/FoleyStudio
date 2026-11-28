package com.foleyrec.app.audio

import android.content.Context
import android.net.Uri
import android.os.SystemClock
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.exoplayer.ExoPlayer
import com.foleyrec.app.data.Take
import java.io.File
import kotlin.math.abs

/**
 * Plays recorded takes on top of the video so you can hear the result on the phone.
 *
 * Driven by the editor's position ticker. Each take near the playhead gets its own small audio
 * player, which is kept *cued* - prepared, paused, and already sitting at the right spot -
 * both while the video is parked and shortly before a rolling playhead reaches it. Starting a
 * cued player is close to instant, so a take recorded a moment ago is heard in sync as soon
 * as you press play.
 *
 * Preview accuracy is a few tens of ms; the exported timestamps, not this mixer, are what
 * Blender uses. Main thread only.
 */
class TakeMixer(private val context: Context) {
    private class Voice(val player: ExoPlayer) {
        var lastCorrectionAt = 0L
    }

    private val voices = HashMap<String, Voice>()

    /**
     * @param videoPlaying false while the video is parked: players are only cued, never started.
     */
    fun update(positionMs: Long, videoPlaying: Boolean, takes: List<Take>, fileOf: (Take) -> File) {
        val live = HashSet<String>()
        for (take in takes) {
            val start = take.placedStartMs
            val inside = positionMs in start until take.placedEndMs
            val approaching = positionMs in (start - PRELOAD_MS) until start
            if (!inside && !approaching) continue

            live += take.id
            val voice = voices.getOrPut(take.id) { Voice(newPlayer(fileOf(take))) }
            val p = voice.player
            val want = (positionMs - start).coerceAtLeast(0)

            if (!videoPlaying || !inside) {
                // Cue: hold at the spot the playhead will meet.
                if (p.playWhenReady) p.pause()
                if (abs(p.currentPosition - want) > CUE_TOLERANCE_MS) p.seekTo(want)
            } else if (!p.playWhenReady) {
                if (abs(p.currentPosition - want) > CUE_TOLERANCE_MS) p.seekTo(want)
                p.play()
            } else if (p.isPlaying && abs(p.currentPosition - want) > DRIFT_MS) {
                // Pull a wandering player back, but not more often than it can recover: a seek
                // costs the output latency again, and on slow outputs (Bluetooth) correcting
                // every tick would stutter forever.
                val now = SystemClock.uptimeMillis()
                if (now - voice.lastCorrectionAt > CORRECTION_COOLDOWN_MS) {
                    voice.lastCorrectionAt = now
                    p.seekTo(want)
                }
            }
        }
        val stale = voices.keys - live
        for (id in stale) voices.remove(id)?.player?.release()
    }

    fun pauseAll() {
        for (v in voices.values) v.player.pause()
    }

    /** Drop a take's player, e.g. before its file is deleted. */
    fun forget(takeId: String) {
        voices.remove(takeId)?.player?.release()
    }

    fun release() {
        for (v in voices.values) v.player.release()
        voices.clear()
    }

    private fun newPlayer(file: File): ExoPlayer =
        ExoPlayer.Builder(context).build().apply {
            setMediaItem(MediaItem.fromUri(Uri.fromFile(file)))
            repeatMode = Player.REPEAT_MODE_OFF
            playWhenReady = false
            prepare()
        }

    private companion object {
        const val PRELOAD_MS = 1500L
        const val CUE_TOLERANCE_MS = 40L
        const val DRIFT_MS = 90L
        const val CORRECTION_COOLDOWN_MS = 1500L
    }
}
