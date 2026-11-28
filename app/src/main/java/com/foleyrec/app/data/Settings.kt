package com.foleyrec.app.data

import android.content.Context

/** App-wide recording preferences. */
class Settings(context: Context) {
    private val prefs = context.getSharedPreferences("settings", Context.MODE_PRIVATE)

    /** Silence the video's own audio while the mic is open, so it does not bleed into the take. */
    var muteWhileRecording: Boolean
        get() = prefs.getBoolean("mute_while_recording", true)
        set(v) = prefs.edit().putBoolean("mute_while_recording", v).apply()

    /** Seconds of 3-2-1 before the video rolls. 0 = start immediately. */
    var countdownSec: Int
        get() = prefs.getInt("countdown_sec", 0)
        set(v) = prefs.edit().putInt("countdown_sec", v.coerceIn(0, 10)).apply()

    /** Use the unprocessed microphone path (no automatic gain / noise suppression). */
    var rawInput: Boolean
        get() = prefs.getBoolean("raw_input", false)
        set(v) = prefs.edit().putBoolean("raw_input", v).apply()

    /** Play existing takes along with the video during normal playback. */
    var playTakes: Boolean
        get() = prefs.getBoolean("play_takes", true)
        set(v) = prefs.edit().putBoolean("play_takes", v).apply()

    /** Hand files to other apps as FLAC (lossless, about half the size) instead of WAV. */
    var shareAsFlac: Boolean
        get() = prefs.getBoolean("share_as_flac", false)
        set(v) = prefs.edit().putBoolean("share_as_flac", v).apply()

    /** Offset applied to every new take, for phones whose recordings land consistently early/late. */
    var defaultOffsetMs: Int
        get() = prefs.getInt("default_offset_ms", 0)
        set(v) = prefs.edit().putInt("default_offset_ms", v.coerceIn(-2000, 2000)).apply()
}
