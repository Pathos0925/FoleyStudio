package com.foleyrec.app.audio

import android.media.AudioFormat
import android.media.MediaCodec
import android.media.MediaFormat
import android.os.SystemClock
import java.io.File
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.MessageDigest

/**
 * Lossless FLAC copies of the app's WAV files, made with the platform's FLAC encoder.
 *
 * Everything is recorded and kept as WAV; FLAC is produced only when something is shared, so a
 * failure here can never cost a recording.
 */
object Flac {
    private const val MIME = MediaFormat.MIMETYPE_AUDIO_FLAC
    private const val STALL_MS = 10_000L

    /** Encodes a 16-bit PCM WAV written by [Wav] into [flac]. Throws if it cannot. */
    fun fromWav(wav: File, flac: File) {
        RandomAccessFile(wav, "r").use { input ->
            val header = ByteArray(Wav.HEADER_BYTES)
            input.readFully(header)
            val h = ByteBuffer.wrap(header).order(ByteOrder.LITTLE_ENDIAN)
            require(String(header, 0, 4, Charsets.US_ASCII) == "RIFF" && String(header, 8, 4, Charsets.US_ASCII) == "WAVE") { "Not a WAV file" }
            val channels = h.getShort(22).toInt()
            val sampleRate = h.getInt(24)
            require(h.getShort(34).toInt() == 16) { "Only 16-bit audio can be converted" }
            val frameBytes = channels * 2
            val totalFrames = (input.length() - Wav.HEADER_BYTES) / frameBytes

            val format = MediaFormat.createAudioFormat(MIME, sampleRate, channels).apply {
                setInteger(MediaFormat.KEY_PCM_ENCODING, AudioFormat.ENCODING_PCM_16BIT)
                setInteger(MediaFormat.KEY_FLAC_COMPRESSION_LEVEL, 5)
                setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, 64 * 1024)
            }
            val md5 = MessageDigest.getInstance("MD5")
            val codec = MediaCodec.createEncoderByType(MIME)
            try {
                codec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
                codec.start()
                flac.parentFile?.mkdirs()
                flac.outputStream().buffered().use { out ->
                    val info = MediaCodec.BufferInfo()
                    val chunk = ByteArray(32 * 1024)
                    var framesIn = 0L
                    var inputDone = false
                    var lastProgress = SystemClock.uptimeMillis()
                    while (true) {
                        if (!inputDone) {
                            val index = codec.dequeueInputBuffer(10_000)
                            if (index >= 0) {
                                val buffer = codec.getInputBuffer(index) ?: error("No input buffer")
                                buffer.clear()
                                val want = minOf(buffer.remaining(), chunk.size) / frameBytes * frameBytes
                                val n = input.read(chunk, 0, want)
                                val timeUs = framesIn * 1_000_000 / sampleRate
                                if (n <= 0) {
                                    codec.queueInputBuffer(index, 0, 0, timeUs, MediaCodec.BUFFER_FLAG_END_OF_STREAM)
                                    inputDone = true
                                } else {
                                    md5.update(chunk, 0, n)
                                    buffer.put(chunk, 0, n)
                                    codec.queueInputBuffer(index, 0, n, timeUs, 0)
                                    framesIn += n / frameBytes
                                }
                                lastProgress = SystemClock.uptimeMillis()
                            }
                        }
                        val index = codec.dequeueOutputBuffer(info, 10_000)
                        if (index >= 0) {
                            // Stream header first (as codec config), then the audio frames: written
                            // back to back they are a complete .flac file.
                            if (info.size > 0) {
                                val buffer = codec.getOutputBuffer(index) ?: error("No output buffer")
                                val bytes = ByteArray(info.size)
                                buffer.position(info.offset)
                                buffer.get(bytes)
                                out.write(bytes)
                            }
                            codec.releaseOutputBuffer(index, false)
                            lastProgress = SystemClock.uptimeMillis()
                            if (info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) break
                        }
                        check(SystemClock.uptimeMillis() - lastProgress < STALL_MS) { "The FLAC encoder stopped responding" }
                    }
                }
            } finally {
                try {
                    codec.stop()
                } catch (_: Exception) {
                }
                codec.release()
            }
            patchStreamInfo(flac, totalFrames, md5.digest())
        }
    }

    /**
     * A streaming encoder cannot go back and fill in the file's length or checksum, so the
     * header says "unknown" for both and some software then shows no duration. Fill them in.
     *
     * Layout: `fLaC`, a 4-byte block header, then STREAMINFO, in which the sample count is the
     * low 36 bits ending at byte 25 of the file and the MD5 of the raw samples is bytes 26..41.
     *
     * @return false if the file does not start the expected way (it is left untouched).
     */
    fun patchStreamInfo(flac: File, totalFrames: Long, pcmMd5: ByteArray): Boolean {
        require(pcmMd5.size == 16)
        RandomAccessFile(flac, "rw").use { f ->
            if (f.length() < 42) return false
            val head = ByteArray(8)
            f.readFully(head)
            val isFlac = String(head, 0, 4, Charsets.US_ASCII) == "fLaC"
            val isStreamInfo = head[4].toInt() and 0x7F == 0
            val length = (head[5].toInt() and 0xFF shl 16) or (head[6].toInt() and 0xFF shl 8) or (head[7].toInt() and 0xFF)
            if (!isFlac || !isStreamInfo || length != 34) return false

            f.seek(21)
            val shared = f.read() // high nibble: last 4 bits of bits-per-sample; low nibble: top of the count
            f.seek(21)
            f.write((shared and 0xF0) or ((totalFrames shr 32).toInt() and 0x0F))
            f.write(ByteBuffer.allocate(4).putInt((totalFrames and 0xFFFFFFFFL).toInt()).array())
            f.write(pcmMd5)
            return true
        }
    }
}
