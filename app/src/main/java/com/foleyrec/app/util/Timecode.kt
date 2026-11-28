package com.foleyrec.app.util

import java.util.Locale
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.floor
import kotlin.math.roundToInt
import kotlin.math.roundToLong

/**
 * Frame/time maths.
 *
 * A paused, exact-seeked player shows the first frame whose timestamp is >= the seek position,
 * so the app always parks the playhead at [msOfFrame] (rounded *down*, i.e. just at or before the
 * frame's timestamp) and labels a parked position with [frameAt] (rounded *up*). The two are
 * exact inverses for whole frames.
 */
object Timecode {
    private val COMMON_FPS = doubleArrayOf(12.0, 15.0, 23.976, 24.0, 25.0, 29.97, 30.0, 48.0, 50.0, 59.94, 60.0, 120.0)
    private const val EPS = 1e-6

    /** Frame shown when the player is parked at [ms]. */
    fun frameAt(ms: Long, fps: Double): Int = ceil(ms * fps / 1000.0 - EPS).toInt().coerceAtLeast(0)

    /** Frame on screen while playing through [ms]. */
    fun frameDuringPlayback(ms: Long, fps: Double): Int = floor(ms * fps / 1000.0 + EPS).toInt().coerceAtLeast(0)

    /** Position to seek to in order to show [frame]. */
    fun msOfFrame(frame: Int, fps: Double): Long = floor(frame * 1000.0 / fps + EPS).toLong().coerceAtLeast(0)

    /** Nearest whole frame, for the manifest's informational `start_frame`. */
    fun nearestFrame(ms: Long, fps: Double): Int = (ms * fps / 1000.0).roundToInt().coerceAtLeast(0)

    /** Snaps a measured rate to a standard one when it is within 0.5%, else rounds to 3 decimals. */
    fun snapFps(raw: Double): Double {
        val nearest = COMMON_FPS.minBy { abs(it - raw) }
        return if (abs(nearest - raw) / nearest < 0.005) nearest else (raw * 1000.0).roundToLong() / 1000.0
    }

    /** `m:ss.mmm` */
    fun format(ms: Long): String {
        val t = ms.coerceAtLeast(0)
        return String.format(Locale.US, "%d:%02d.%03d", t / 60_000, (t / 1000) % 60, t % 1000)
    }

    /** `2.4 s` */
    fun formatLength(ms: Long): String = String.format(Locale.US, "%.1f s", ms / 1000.0)

    fun formatFps(fps: Double): String =
        if (fps == floor(fps)) fps.toInt().toString() else String.format(Locale.US, "%.3f", fps).trimEnd('0')
}
