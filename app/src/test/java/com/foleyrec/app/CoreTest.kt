package com.foleyrec.app

import com.foleyrec.app.audio.Wav
import com.foleyrec.app.data.FoleyJson
import com.foleyrec.app.data.Project
import com.foleyrec.app.util.Timecode
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder

class TimecodeTest {
    @Test
    fun parkingOnAFrameRoundTrips() {
        for (fps in doubleArrayOf(12.0, 23.976, 24.0, 25.0, 29.97, 30.0, 59.94, 60.0, 120.0)) {
            for (frame in 0..5000) {
                val ms = Timecode.msOfFrame(frame, fps)
                assertEquals("fps=$fps frame=$frame", frame, Timecode.frameAt(ms, fps))
                assertEquals("fps=$fps frame=$frame", frame, Timecode.nearestFrame(ms, fps))
            }
        }
    }

    @Test
    fun parkedPositionNeverPassesTheFrameTimestamp() {
        // The player shows the first frame at or after the seek position, so the parked position
        // must sit in (previous frame, this frame].
        for (frame in 1..2000) {
            val ms = Timecode.msOfFrame(frame, 23.976)
            assertTrue(ms <= frame * 1000.0 / 23.976 + 1e-6)
            assertTrue(ms > (frame - 1) * 1000.0 / 23.976)
        }
    }

    @Test
    fun playbackFrameIsTheOneBeingShown() {
        assertEquals(0, Timecode.frameDuringPlayback(41, 24.0))
        assertEquals(1, Timecode.frameDuringPlayback(42, 24.0))
        assertEquals(24, Timecode.frameDuringPlayback(1000, 24.0))
    }

    @Test
    fun snapsMeasuredFrameRates() {
        assertEquals(24.0, Timecode.snapFps(24.004), 0.0)
        assertEquals(23.976, Timecode.snapFps(23.9761), 0.0)
        assertEquals(29.97, Timecode.snapFps(29.969), 0.0)
        assertEquals(60.0, Timecode.snapFps(59.99), 0.0)
        assertEquals(18.5, Timecode.snapFps(18.5), 0.0)
    }

    @Test
    fun formats() {
        assertEquals("0:00.000", Timecode.format(0))
        assertEquals("1:02.345", Timecode.format(62_345))
        assertEquals("24", Timecode.formatFps(24.0))
        assertEquals("23.976", Timecode.formatFps(23.976))
        assertEquals("29.97", Timecode.formatFps(29.97))
    }
}

class WavTest {
    @Test
    fun headerIsCanonical() {
        val h = ByteBuffer.wrap(Wav.header(dataBytes = 96_000, sampleRate = 48_000, channels = 1, bitsPerSample = 16))
            .order(ByteOrder.LITTLE_ENDIAN)
        assertEquals(44, h.capacity())
        assertEquals("RIFF", ascii(h, 0))
        assertEquals(36 + 96_000, h.getInt(4))
        assertEquals("WAVE", ascii(h, 8))
        assertEquals("fmt ", ascii(h, 12))
        assertEquals(16, h.getInt(16))
        assertEquals(1, h.getShort(20).toInt()) // PCM
        assertEquals(1, h.getShort(22).toInt()) // mono
        assertEquals(48_000, h.getInt(24))
        assertEquals(96_000, h.getInt(28)) // byte rate
        assertEquals(2, h.getShort(32).toInt()) // block align
        assertEquals(16, h.getShort(34).toInt())
        assertEquals("data", ascii(h, 36))
        assertEquals(96_000, h.getInt(40))
    }

    @Test
    fun trimsLeadInFrames() {
        val dir = File(System.getProperty("java.io.tmpdir"), "foleyrec-test-${System.nanoTime()}").apply { mkdirs() }
        try {
            val pcm = File(dir, "in.pcm")
            // 100 frames whose sample value is their own index.
            val samples = ByteBuffer.allocate(200).order(ByteOrder.LITTLE_ENDIAN)
            for (i in 0 until 100) samples.putShort(i.toShort())
            pcm.writeBytes(samples.array())

            val wav = File(dir, "out.wav")
            val frames = Wav.pcmToWav(pcm, wav, skipFrames = 30, sampleRate = 48_000)
            assertEquals(70, frames)

            val bytes = wav.readBytes()
            assertEquals(44 + 140, bytes.size)
            val body = ByteBuffer.wrap(bytes, 44, 140).order(ByteOrder.LITTLE_ENDIAN)
            assertEquals(30, body.getShort().toInt()) // first kept sample is frame 30
            assertEquals(140, ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN).getInt(40))
            assertArrayEquals(samples.array().copyOfRange(60, 200), bytes.copyOfRange(44, bytes.size))

            // A mark beyond the end yields an empty, still-valid file.
            assertEquals(0, Wav.pcmToWav(pcm, wav, skipFrames = 500, sampleRate = 48_000))
            assertEquals(44, wav.length())
        } finally {
            dir.deleteRecursively()
        }
    }

    private fun ascii(b: ByteBuffer, at: Int) = String(ByteArray(4) { b.get(at + it) }, Charsets.US_ASCII)
}

/** The fixture is the same file the Blender add-on's test imports: one schema, two readers. */
class ManifestTest {
    private val fixture = File("../testdata/sample_export/foleyrec.json")

    @Test
    fun readsSharedFixture() {
        val project = FoleyJson.decodeFromString(Project.serializer(), fixture.readText())
        assertEquals(Project.FORMAT, project.format)
        assertEquals(Project.VERSION, project.version)
        assertEquals(24.0, project.video.fps, 0.0)
        assertEquals(2, project.takes.size)

        val door = project.takes[1]
        assertEquals("takes/take_002.wav", door.file)
        assertEquals(4375, door.startMs)
        assertEquals(105, door.startFrame)
        assertEquals(-40, door.offsetMs)
        assertEquals(4335, door.placedStartMs)
        assertEquals(Timecode.nearestFrame(door.startMs, project.video.fps), door.startFrame)
    }

    @Test
    fun writesTheSameFieldNamesItReads() {
        val project = FoleyJson.decodeFromString(Project.serializer(), fixture.readText())
        val text = FoleyJson.encodeToString(Project.serializer(), project)
        for (key in listOf(
            "format", "version", "created_at", "file_name", "duration_ms", "fps", "device_uri",
            "start_ms", "start_frame", "offset_ms", "sample_rate", "bit_depth", "channels", "notes",
        )) {
            assertTrue("missing \"$key\"", text.contains("\"$key\""))
        }
        assertEquals(project, FoleyJson.decodeFromString(Project.serializer(), text))
    }
}
