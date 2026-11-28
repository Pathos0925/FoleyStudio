package com.foleyrec.app

import com.foleyrec.app.audio.Flac
import com.foleyrec.app.audio.Wav
import com.foleyrec.app.data.Cue
import com.foleyrec.app.data.CueFile
import com.foleyrec.app.data.CueGroup
import com.foleyrec.app.data.FoleyJson
import com.foleyrec.app.data.Project
import com.foleyrec.app.data.ProjectStore
import com.foleyrec.app.util.Timecode
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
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

/** The cue fixture was saved by tools/cue_editor (one label added by hand), so this checks the two agree. */
class CueTest {
    private val cueFixture = File("../testdata/sample_cues/clicks_24fps.foleycues.json")
    private val projectFixture = File("../testdata/sample_export/foleyrec.json")

    private fun cues() = FoleyJson.decodeFromString(CueFile.serializer(), cueFixture.readText())

    @Test
    fun readsWhatTheCueEditorWrites() {
        val file = cues()
        assertEquals(CueFile.FORMAT, file.format)
        assertEquals("clicks_24fps.mp4", file.video?.fileName)
        assertEquals(10_000L, file.video?.durationMs)
        assertEquals(24.0, file.video!!.fps, 0.0)
        assertEquals(listOf("Events", "Door"), file.groups.map { it.name })
        assertEquals(listOf(1000L, 2041L), file.groups[0].cues.map { it.timeMs })
        assertEquals("slam", file.groups[1].cues.single().label)
        // The editor stores a cue on frame k at the same millisecond the app parks on for frame k.
        assertEquals(Timecode.msOfFrame(49, 24.0), file.groups[0].cues[1].timeMs)
        assertEquals(49, Timecode.frameAt(file.groups[0].cues[1].timeMs, 24.0))
    }

    @Test
    fun choosesWhichCuesToShow() {
        val groups = cues().groups
        val base = FoleyJson.decodeFromString(Project.serializer(), projectFixture.readText()).copy(cueGroups = groups)

        val all = base.copy(cueView = Project.CUES_ALL).visibleCues()
        assertEquals(listOf(1000L, 2041L, 2500L), all.map { it.timeMs }) // merged across groups, in time order
        assertEquals(listOf("Events", "Events", "slam"), all.map { it.label }) // unlabelled cues show their group's name
        assertEquals(groups[1].color, all.last().color)

        assertEquals(listOf(2500L), base.copy(cueView = groups[1].id).visibleCues().map { it.timeMs })
        assertTrue(base.copy(cueView = Project.CUES_HIDDEN).visibleCues().isEmpty())
    }

    @Test
    fun tidiesImportedGroups() {
        val messy = listOf(
            CueGroup(id = "", name = "  ", color = "red", cues = listOf(Cue(900), Cue(-5), Cue(100))),
            CueGroup(id = "a", name = "A", color = "#00ff00"),
            CueGroup(id = "a", name = "A again", color = "#12345"),
            CueGroup(id = Project.CUES_ALL, name = "Star"),
        )
        val clean = ProjectStore.cleanCueGroups(messy)
        assertEquals(4, clean.map { it.id }.toSet().size) // ids made unique
        assertTrue(clean.none { it.id.isBlank() || it.id == Project.CUES_ALL }) // and never a reserved value
        assertEquals("Group 1", clean[0].name)
        assertEquals("#F5A524", clean[0].color) // not #RRGGBB -> default
        assertEquals("#00ff00", clean[1].color)
        assertEquals("#F5A524", clean[2].color)
        assertEquals(listOf(100L, 900L), clean[0].cues.map { it.timeMs }) // sorted, negatives dropped
    }

    @Test
    fun cuesAndMuteSurviveAProjectRoundTrip() {
        val project = FoleyJson.decodeFromString(Project.serializer(), projectFixture.readText())
        assertTrue(project.cueGroups.isEmpty()) // older project files simply have none
        assertTrue(project.takes.none { it.muted })

        val edited = project.copy(
            cueGroups = cues().groups,
            cueView = "x",
            takes = project.takes.mapIndexed { i, t -> t.copy(muted = i == 0, group = if (i == 0) cues().groups[0].id else "") },
        )
        assertTrue(project.takes.all { it.group.isEmpty() }) // takes from before groups existed have none
        val text = FoleyJson.encodeToString(Project.serializer(), edited)
        for (key in listOf("cue_groups", "cue_view", "time_ms", "muted", "group")) assertTrue("missing \"$key\"", text.contains("\"$key\""))
        assertEquals(edited, FoleyJson.decodeFromString(Project.serializer(), text))
    }
}

class FlacHeaderTest {
    /** `fLaC` + a STREAMINFO block as a streaming encoder leaves it: 48 kHz, mono, 16-bit, length and MD5 zero. */
    private fun streamingHeader(): ByteArray {
        val b = ByteArray(42 + 10) // header, then a little stand-in audio data
        "fLaC".toByteArray(Charsets.US_ASCII).copyInto(b, 0)
        b[4] = 0x00 // block type 0 = STREAMINFO, not the last block
        b[7] = 34 // block length
        b[8] = 0x10; b[10] = 0x10 // min / max block size 4096
        // 20 bits sample rate 48000 (0x0BB80), 3 bits channels-1 (0), 5 bits bits-1 (15), then 36 bits of length.
        b[18] = 0x0B; b[19] = 0xB8.toByte(); b[20] = 0x00; b[21] = 0xF0.toByte()
        for (i in 42 until b.size) b[i] = 0x55
        return b
    }

    @Test
    fun fillsInLengthAndChecksumWithoutTouchingAnythingElse() {
        val file = File.createTempFile("foleyrec", ".flac")
        try {
            val before = streamingHeader()
            file.writeBytes(before)
            val md5 = ByteArray(16) { (it + 1).toByte() }
            // More than 32 bits of frames, to exercise the 4 bits that share a byte with the bit depth.
            val frames = 0x3_1234_5678L
            assertTrue(Flac.patchStreamInfo(file, frames, md5))

            val after = file.readBytes()
            assertEquals(before.size, after.size)
            assertEquals(0xF3, after[21].toInt() and 0xFF) // bit-depth nibble kept, top of the count added
            assertEquals(0x12345678, ByteBuffer.wrap(after, 22, 4).int)
            assertArrayEquals(md5, after.copyOfRange(26, 42))
            assertArrayEquals(before.copyOfRange(0, 21), after.copyOfRange(0, 21)) // rate, block sizes untouched
            assertArrayEquals(before.copyOfRange(42, before.size), after.copyOfRange(42, after.size)) // audio untouched
        } finally {
            file.delete()
        }
    }

    @Test
    fun leavesOtherFilesAlone() {
        val file = File.createTempFile("foleyrec", ".bin")
        try {
            val notFlac = streamingHeader().also { it[0] = 'R'.code.toByte() }
            file.writeBytes(notFlac)
            assertFalse(Flac.patchStreamInfo(file, 1000, ByteArray(16)))
            assertArrayEquals(notFlac, file.readBytes())

            file.writeBytes(ByteArray(10))
            assertFalse(Flac.patchStreamInfo(file, 1000, ByteArray(16)))
        } finally {
            file.delete()
        }
    }
}
