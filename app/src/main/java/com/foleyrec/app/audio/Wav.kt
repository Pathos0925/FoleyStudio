package com.foleyrec.app.audio

import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder

object Wav {
    const val HEADER_BYTES = 44

    /** Canonical 44-byte PCM WAV header. */
    fun header(dataBytes: Int, sampleRate: Int, channels: Int, bitsPerSample: Int): ByteArray {
        val blockAlign = channels * bitsPerSample / 8
        val ascii = Charsets.US_ASCII
        return ByteBuffer.allocate(HEADER_BYTES).order(ByteOrder.LITTLE_ENDIAN).apply {
            put("RIFF".toByteArray(ascii))
            putInt(36 + dataBytes)
            put("WAVE".toByteArray(ascii))
            put("fmt ".toByteArray(ascii))
            putInt(16)
            putShort(1) // PCM
            putShort(channels.toShort())
            putInt(sampleRate)
            putInt(sampleRate * blockAlign)
            putShort(blockAlign.toShort())
            putShort(bitsPerSample.toShort())
            put("data".toByteArray(ascii))
            putInt(dataBytes)
        }.array()
    }

    /**
     * Wraps raw PCM in a WAV file, dropping the first [skipFrames] frames (the audio captured
     * before the video actually started moving).
     *
     * @return number of frames written.
     */
    fun pcmToWav(
        pcm: File,
        wav: File,
        skipFrames: Long,
        sampleRate: Int,
        channels: Int = 1,
        bitsPerSample: Int = 16,
    ): Long {
        val frameBytes = channels * bitsPerSample / 8
        val totalFrames = pcm.length() / frameBytes
        val skip = skipFrames.coerceIn(0, totalFrames)
        val frames = totalFrames - skip
        val dataBytes = frames * frameBytes
        require(dataBytes <= Int.MAX_VALUE - 36) { "Recording too long for a WAV file" }

        wav.parentFile?.mkdirs()
        FileInputStream(pcm).use { input ->
            FileOutputStream(wav).use { output ->
                output.write(header(dataBytes.toInt(), sampleRate, channels, bitsPerSample))
                input.channel.position(skip * frameBytes)
                val buf = ByteArray(64 * 1024)
                var remaining = dataBytes
                while (remaining > 0) {
                    val n = input.read(buf, 0, minOf(buf.size.toLong(), remaining).toInt())
                    if (n < 0) break
                    output.write(buf, 0, n)
                    remaining -= n
                }
            }
        }
        return frames
    }
}
