package com.foleyrec.app.data

import android.content.Context
import com.foleyrec.app.audio.Flac
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.builtins.ListSerializer
import java.io.File

/** A sound made in the plain recorder: no video, no timing, just a file with a name. */
@Serializable
data class Recording(
    val id: String,
    val name: String,
    /** WAV file name inside the recordings folder. */
    val file: String,
    @SerialName("duration_ms") val durationMs: Long,
    @SerialName("sample_rate") val sampleRate: Int,
    @SerialName("created_at") val createdAt: String,
)

/**
 * Plain recordings live in `files/recordings/` as WAV files, listed in `recordings.json`.
 * All methods touch the disk: call them off the main thread.
 */
class RecordingStore(private val context: Context) {
    private val dir = File(context.filesDir, "recordings")
    private val index = File(dir, "recordings.json")
    private val listSerializer = ListSerializer(Recording.serializer())

    fun file(recording: Recording): File = File(dir, recording.file)

    /** Newest first. Entries whose audio has gone missing are dropped. */
    fun list(): List<Recording> {
        if (!index.isFile) return emptyList()
        return try {
            FoleyJson.decodeFromString(listSerializer, index.readText())
                .filter { file(it).isFile }
                .sortedByDescending { it.createdAt }
        } catch (_: Exception) {
            emptyList()
        }
    }

    /** Where the next recording's WAV should be written, with the name it will be listed under. */
    fun newRecording(sampleRate: Int): Recording {
        dir.mkdirs()
        val existing = list()
        val number = (existing.mapNotNull { NUMBERED.matchEntire(it.name)?.groupValues?.get(1)?.toIntOrNull() }.maxOrNull() ?: 0) + 1
        val id = ProjectStore.newId()
        return Recording(
            id = id,
            name = "Sound $number",
            file = "rec_$id.wav",
            durationMs = 0,
            sampleRate = sampleRate,
            createdAt = ProjectStore.now(),
        )
    }

    fun add(recording: Recording) = write(list().filterNot { it.id == recording.id } + recording)

    fun rename(id: String, name: String) = write(list().map { if (it.id == id) it.copy(name = name.trim().ifBlank { it.name }) else it })

    fun delete(recording: Recording) {
        write(list().filterNot { it.id == recording.id })
        file(recording).delete()
    }

    /**
     * A copy named after the recording, in the cache folder that sharing is allowed to read:
     * the WAV as it is, or a FLAC made from it.
     */
    fun shareable(recording: Recording, flac: Boolean): File {
        val out = File(context.cacheDir, "exports").apply {
            deleteRecursively() // only the latest shared file needs to exist
            mkdirs()
        }
        val base = ProjectStore.safeFileName(recording.name)
        return if (flac) {
            File(out, "$base.flac").also { Flac.fromWav(file(recording), it) }
        } else {
            File(out, "$base.wav").also { file(recording).copyTo(it, overwrite = true) }
        }
    }

    private fun write(recordings: List<Recording>) {
        dir.mkdirs()
        val tmp = File(dir, "recordings.json.tmp")
        tmp.writeText(FoleyJson.encodeToString(listSerializer, recordings))
        if (!tmp.renameTo(index)) {
            index.delete()
            check(tmp.renameTo(index)) { "Could not save the list of recordings" }
        }
    }

    private companion object {
        val NUMBERED = Regex("""Sound (\d+)""")
    }
}
