package com.foleyrec.app.audio

import android.annotation.SuppressLint
import android.content.Context
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.media.AudioTimestamp
import android.media.MediaRecorder
import java.io.BufferedOutputStream
import java.io.File
import java.io.FileOutputStream
import java.util.concurrent.atomic.AtomicLong
import kotlin.concurrent.thread
import kotlin.math.abs

/**
 * Captures mono 16-bit PCM to a raw file and remembers exactly which captured frame lines up
 * with the moment the video started playing.
 *
 * The microphone is opened *before* the video starts, so nothing at the head of the sound is
 * lost while the player spins up. [mark] is called the instant playback begins; on [stop] the
 * mark is converted into a frame index so the caller can trim the lead-in away. The conversion
 * uses the audio HAL's own capture timestamps when available, which removes the input-buffer
 * latency that a simple "frames read so far" count would bake into every take.
 */
class TakeRecorder(
    private val audioSource: Int,
    val sampleRate: Int = 48_000,
) {
    data class Result(
        /** Frames in the raw file. */
        val totalFrames: Long,
        /** Frame that coincides with video start, or -1 if [mark] was never called. */
        val markFrame: Long,
    )

    /** Peak level of the most recent chunk, 0..1. Read from any thread. */
    @Volatile
    var peak: Float = 0f
        private set

    /** Set if the capture thread died; surfaced to the user after [stop]. */
    @Volatile
    var failure: String? = null
        private set

    /** Frames captured so far. Read from any thread. */
    val capturedFrames: Long get() = framesRead.get()

    private var record: AudioRecord? = null
    private var worker: Thread? = null
    @Volatile private var running = false

    private val framesRead = AtomicLong(0)
    @Volatile private var markNanos = 0L
    @Volatile private var markFallbackFrame = -1L
    @Volatile private var refinedNanos = 0L

    // Latest HAL timestamp: "frame N was captured at monotonic time T".
    @Volatile private var tsFrame = -1L
    @Volatile private var tsNanos = 0L
    private var tsLocked = false // capture thread only

    @SuppressLint("MissingPermission") // The UI requests RECORD_AUDIO before calling start().
    fun start(pcmFile: File) {
        check(record == null) { "Recorder already started" }
        val channel = AudioFormat.CHANNEL_IN_MONO
        val encoding = AudioFormat.ENCODING_PCM_16BIT
        val minBuf = AudioRecord.getMinBufferSize(sampleRate, channel, encoding)
        require(minBuf > 0) { "This device cannot record at $sampleRate Hz" }
        val bufBytes = maxOf(minBuf * 2, sampleRate / 5 * 2) // at least 200 ms of headroom

        val rec = AudioRecord(audioSource, sampleRate, channel, encoding, bufBytes)
        if (rec.state != AudioRecord.STATE_INITIALIZED) {
            rec.release()
            error("Microphone unavailable")
        }
        rec.startRecording()
        if (rec.recordingState != AudioRecord.RECORDSTATE_RECORDING) {
            rec.release()
            error("Microphone is in use by another app")
        }
        record = rec
        running = true

        worker = thread(name = "foley-capture", priority = Thread.MAX_PRIORITY) {
            val chunk = ByteArray(sampleRate / 50 * 2) // 20 ms
            val ts = AudioTimestamp()
            try {
                BufferedOutputStream(FileOutputStream(pcmFile), 64 * 1024).use { out ->
                    while (running) {
                        val n = rec.read(chunk, 0, chunk.size)
                        if (n < 0) {
                            failure = "Microphone read failed ($n)"
                            break
                        }
                        if (n == 0) continue
                        out.write(chunk, 0, n)
                        framesRead.addAndGet(n / 2L)
                        // Keep the timestamp nearest the mark: the latest one before it, then
                        // the first one after. Converting the mark from a timestamp taken
                        // minutes later would let drift between the audio clock and the system
                        // clock leak into the trim point.
                        if (!tsLocked && rec.getTimestamp(ts, AudioTimestamp.TIMEBASE_MONOTONIC) == AudioRecord.SUCCESS) {
                            val marked = markNanos != 0L
                            tsNanos = ts.nanoTime
                            tsFrame = ts.framePosition
                            if (marked) tsLocked = true
                        }
                        peak = peakOf(chunk, n)
                    }
                }
            } catch (e: Exception) {
                failure = e.message ?: e.javaClass.simpleName
            }
        }
    }

    /** Call on the instant the player reports that playback started. */
    fun mark() {
        if (markNanos != 0L) return
        markFallbackFrame = framesRead.get()
        markNanos = System.nanoTime()
    }

    /**
     * Replaces the instant given to [mark] with a better one (a `System.nanoTime()` value).
     *
     * "Playback started" fires when the player *accepts* the play command; picture and sound
     * come out a little later (output latency). Once the video is rolling the editor measures
     * its real clock and back-computes when the start position was truly on screen.
     */
    fun refineMark(nanos: Long) {
        if (markNanos == 0L) return
        if (abs(nanos - markNanos) < 1_000_000_000L) refinedNanos = nanos
    }

    /** Stops capture and blocks until the raw file is flushed. Call off the main thread. */
    fun stop(): Result {
        running = false
        val rec = record
        try {
            rec?.stop()
        } catch (_: IllegalStateException) {
        }
        worker?.join(2_000)
        rec?.release()
        record = null
        peak = 0f

        val total = framesRead.get()
        if (markNanos == 0L) return Result(total, -1)

        val at = if (refinedNanos != 0L) refinedNanos else markNanos
        // Without HAL timestamps: frames read when mark() ran, shifted by any refinement.
        var mark = markFallbackFrame + (at - markNanos) * sampleRate / 1_000_000_000L
        if (tsFrame >= 0) {
            val estimate = tsFrame + (at - tsNanos) * sampleRate / 1_000_000_000L
            // Trust the HAL unless it disagrees wildly with what we actually read.
            if (abs(estimate - mark) < sampleRate / 2) mark = estimate
        }
        return Result(total, mark.coerceIn(0, total))
    }

    private fun peakOf(buf: ByteArray, len: Int): Float {
        var max = 0
        var i = 0
        while (i + 1 < len) {
            val s = abs((buf[i].toInt() and 0xFF) or (buf[i + 1].toInt() shl 8))
            if (s > max) max = s
            i += 2
        }
        return (max / 32768f).coerceAtMost(1f)
    }

    companion object {
        /**
         * "Raw" asks for the unprocessed mic path (no AGC / noise suppression), which is what you
         * want for foley; devices without it fall back to the lightly-processed recognition path.
         */
        fun sourceFor(context: Context, raw: Boolean): Int {
            if (!raw) return MediaRecorder.AudioSource.MIC
            val am = context.getSystemService(AudioManager::class.java)
            val unprocessed = am?.getProperty(AudioManager.PROPERTY_SUPPORT_AUDIO_SOURCE_UNPROCESSED) == "true"
            return if (unprocessed) MediaRecorder.AudioSource.UNPROCESSED else MediaRecorder.AudioSource.VOICE_RECOGNITION
        }
    }
}
