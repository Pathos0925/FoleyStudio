package com.foleyrec.app.audio

import android.content.Context
import android.net.Uri
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.exoplayer.ExoPlayer
import com.foleyrec.app.data.Take
import java.io.File
import kotlin.math.abs

/**
 * Plays recorded takes on top of the video so you can hear the result on the phone.
 *
 * Driven by the editor's position ticker: each take gets its own small audio player, prepared
 * shortly before the playhead reaches it, started as the playhead enters it and nudged back in
 * line if it drifts. Preview accuracy is a few tens of ms - the exported timestamps, not this
 * mixer, are what Blender uses. Main thread only.
 */
class TakeMixer(private val context: Context) {
    private val players = HashMap<String, ExoPlayer>()

    fun update(positionMs: Long, takes: List<Take>, fileOf: (Take) -> File) {
        val live = HashSet<String>()
        for (take in takes) {
            val start = take.placedStartMs
            val end = take.placedEndMs
            when {
                positionMs in start until end -> {
                    live += take.id
                    val p = obtain(take, fileOf)
                    val want = positionMs - start
                    if (!p.playWhenReady) {
                        p.seekTo(want)
                        p.play()
                    } else if (p.isPlaying && abs(p.currentPosition - want) > DRIFT_MS) {
                        p.seekTo(want)
                    }
                }
                positionMs in (start - PRELOAD_MS) until start -> {
                    live += take.id
                    obtain(take, fileOf)
                }
            }
        }
        val stale = players.keys - live
        for (id in stale) players.remove(id)?.release()
    }

    fun pauseAll() {
        for (p in players.values) p.pause()
    }

    /** Drop a take's player, e.g. before its file is deleted. */
    fun forget(takeId: String) {
        players.remove(takeId)?.release()
    }

    fun release() {
        for (p in players.values) p.release()
        players.clear()
    }

    private fun obtain(take: Take, fileOf: (Take) -> File): ExoPlayer =
        players.getOrPut(take.id) {
            ExoPlayer.Builder(context).build().apply {
                setMediaItem(MediaItem.fromUri(Uri.fromFile(fileOf(take))))
                repeatMode = Player.REPEAT_MODE_OFF
                playWhenReady = false
                prepare()
            }
        }

    private companion object {
        const val PRELOAD_MS = 1500L
        const val DRIFT_MS = 90L
    }
}
