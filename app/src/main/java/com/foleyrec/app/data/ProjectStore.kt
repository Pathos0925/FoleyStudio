package com.foleyrec.app.data

import android.content.Context
import android.content.Intent
import android.net.Uri
import com.foleyrec.app.audio.Flac
import com.foleyrec.app.video.VideoProbe
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File
import java.time.Instant
import java.time.temporal.ChronoUnit
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream

/**
 * Projects live in app-private storage, one folder each:
 *
 *     files/projects/<id>/project.json
 *     files/projects/<id>/takes/take_001.wav
 *     files/projects/<id>/video.mp4        (only when the source could not be referenced in place)
 */
class ProjectStore(private val context: Context) {
    private val root = File(context.filesDir, "projects")

    fun dir(projectId: String): File = File(root, projectId)

    fun takeFile(projectId: String, take: Take): File = File(dir(projectId), take.file)

    fun list(): List<Project> =
        (root.listFiles() ?: emptyArray())
            .mapNotNull { load(it.name) }
            .sortedByDescending { it.createdAt }

    fun load(projectId: String): Project? {
        val file = File(dir(projectId), PROJECT_FILE)
        if (!file.isFile) return null
        return try {
            FoleyJson.decodeFromString(Project.serializer(), file.readText())
        } catch (_: Exception) {
            null
        }
    }

    /** Atomic: a crash mid-write never leaves a truncated project file. */
    fun save(project: Project) {
        val dir = dir(project.id).apply { mkdirs() }
        val tmp = File(dir, "$PROJECT_FILE.tmp")
        tmp.writeText(FoleyJson.encodeToString(Project.serializer(), project))
        val dest = File(dir, PROJECT_FILE)
        if (!tmp.renameTo(dest)) {
            dest.delete()
            check(tmp.renameTo(dest)) { "Could not write project file" }
        }
    }

    fun delete(project: Project) {
        releaseVideoPermission(project.video.deviceUri, exceptProjectId = project.id)
        dir(project.id).deleteRecursively()
    }

    /** Relative path + file for the next recording. Numbers are never reused within a project. */
    fun nextTakeFile(project: Project): Pair<String, File> {
        val used = project.takes.mapNotNull { TAKE_NUMBER.find(it.file)?.groupValues?.get(1)?.toIntOrNull() }
        val onDisk = (File(dir(project.id), TAKES_DIR).list() ?: emptyArray())
            .mapNotNull { TAKE_NUMBER.find(it)?.groupValues?.get(1)?.toIntOrNull() }
        val n = ((used + onDisk).maxOrNull() ?: 0) + 1
        val rel = "$TAKES_DIR/take_%03d.wav".format(n)
        return rel to File(dir(project.id), rel)
    }

    /**
     * Creates a project for [uri]. The video is referenced in place when Android lets us keep
     * access across restarts (anything from the system file picker); otherwise - e.g. a one-shot
     * "Open with" grant - it is copied into the project folder.
     */
    suspend fun create(uri: Uri): Project = withContext(Dispatchers.IO) {
        val probe = VideoProbe.probe(context, uri)
        val id = newId()
        val dir = dir(id)
        File(dir, TAKES_DIR).mkdirs()
        try {
            val videoUri = keepAccess(uri) ?: copyVideoIn(uri, dir, probe.fileName)
            val project = Project(
                id = id,
                name = probe.fileName.substringBeforeLast('.').ifBlank { "Untitled" },
                createdAt = now(),
                video = VideoInfo(
                    fileName = probe.fileName,
                    durationMs = probe.durationMs,
                    fps = probe.fps,
                    width = probe.width,
                    height = probe.height,
                    deviceUri = videoUri.toString(),
                ),
            )
            save(project)
            project
        } catch (e: Exception) {
            dir.deleteRecursively()
            throw e
        }
    }

    /**
     * Describes a re-picked video (moved/deleted source) for [project]. Does not save: the
     * caller swaps the result into the project, which may have changed in the meantime.
     */
    suspend fun relinkVideo(project: Project, uri: Uri): VideoInfo = withContext(Dispatchers.IO) {
        val probe = VideoProbe.probe(context, uri)
        val videoUri = keepAccess(uri) ?: copyVideoIn(uri, dir(project.id), probe.fileName)
        val video = project.video.copy(
            fileName = probe.fileName,
            durationMs = probe.durationMs,
            width = probe.width,
            height = probe.height,
            deviceUri = videoUri.toString(),
        )
        if (project.video.deviceUri != video.deviceUri) {
            releaseVideoPermission(project.video.deviceUri, exceptProjectId = project.id)
        }
        video
    }

    /**
     * Reads a cue file made by the PC cue editor. Throws with a user-facing message if the file
     * is not one.
     */
    suspend fun readCues(uri: Uri): CueFile = withContext(Dispatchers.IO) {
        val text = context.contentResolver.openInputStream(uri)?.use { input ->
            // A cue file is a few KB; refuse to slurp something huge picked by mistake.
            val bytes = input.readNBytesCompat(MAX_CUE_FILE_BYTES + 1)
            require(bytes.size <= MAX_CUE_FILE_BYTES) { "That file is too big to be a cue file" }
            bytes.toString(Charsets.UTF_8)
        } ?: error("Couldn't read that file")
        val file = try {
            FoleyJson.decodeFromString(CueFile.serializer(), text)
        } catch (_: Exception) {
            error("That isn't a FoleyRec cue file")
        }
        require(file.format == CueFile.FORMAT) { "That isn't a FoleyRec cue file" }
        file.copy(groups = cleanCueGroups(file.groups))
    }

    /**
     * Writes `<name>.foleyrec.zip` to the cache: `foleyrec.json` + `takes/`.
     * This is what the Blender add-on imports.
     *
     * @param flac put the takes in as FLAC instead of WAV. The audio is identical; the
     *   manifest's `file` entries point at the `.flac` names.
     */
    suspend fun exportZip(project: Project, flac: Boolean = false): File = withContext(Dispatchers.IO) {
        val outDir = File(context.cacheDir, "exports").apply {
            deleteRecursively() // only the latest export needs to exist
            mkdirs()
        }
        val zip = File(outDir, "${safeFileName(project.name)}.foleyrec.zip")
        val present = project.takes.filter { takeFile(project.id, it).isFile }
        val exported = present.map { if (flac) it.copy(file = it.file.substringBeforeLast('.') + ".flac") else it }
        val manifest = project.copy(video = project.video.copy(deviceUri = ""), takes = exported)
        val scratch = File(context.cacheDir, "flac_tmp.flac")
        try {
            ZipOutputStream(zip.outputStream().buffered()).use { out ->
                out.putNextEntry(ZipEntry(MANIFEST_FILE))
                out.write(FoleyJson.encodeToString(Project.serializer(), manifest).toByteArray())
                out.closeEntry()
                for ((take, entry) in present.zip(exported)) {
                    val wav = takeFile(project.id, take)
                    val source = if (flac) scratch.also { Flac.fromWav(wav, it) } else wav
                    out.putNextEntry(ZipEntry(entry.file))
                    source.inputStream().use { it.copyTo(out) }
                    out.closeEntry()
                }
            }
        } finally {
            scratch.delete()
        }
        zip
    }

    private fun keepAccess(uri: Uri): Uri? {
        if (uri.scheme != "content") return null
        return try {
            context.contentResolver.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
            uri
        } catch (_: SecurityException) {
            null
        }
    }

    private fun copyVideoIn(uri: Uri, dir: File, fileName: String): Uri {
        val ext = fileName.substringAfterLast('.', "mp4").lowercase().filter { it.isLetterOrDigit() }.ifBlank { "mp4" }
        dir.listFiles { f -> f.name.startsWith("video.") }?.forEach { it.delete() }
        val dest = File(dir, "video.$ext")
        val input = context.contentResolver.openInputStream(uri) ?: error("Cannot read the video")
        input.use { src -> dest.outputStream().use { src.copyTo(it, 1 shl 20) } }
        return Uri.fromFile(dest)
    }

    private fun releaseVideoPermission(uriString: String, exceptProjectId: String) {
        if (!uriString.startsWith("content:")) return
        if (list().any { it.id != exceptProjectId && it.video.deviceUri == uriString }) return
        try {
            context.contentResolver.releasePersistableUriPermission(Uri.parse(uriString), Intent.FLAG_GRANT_READ_URI_PERMISSION)
        } catch (_: Exception) {
        }
    }

    companion object {
        const val PROJECT_FILE = "project.json"
        const val MANIFEST_FILE = "foleyrec.json"
        const val TAKES_DIR = "takes"
        private const val MAX_CUE_FILE_BYTES = 2 * 1024 * 1024
        private val HEX_COLOR = Regex("#[0-9a-fA-F]{6}")

        /** Normalises imported groups: unique ids, valid colours, cues sorted and non-negative. */
        fun cleanCueGroups(groups: List<CueGroup>): List<CueGroup> {
            val seen = HashSet<String>()
            return groups.mapIndexed { index, g ->
                var id = g.id.ifBlank { "group${index + 1}" }
                if (id == Project.CUES_ALL) id = "group${index + 1}"
                while (!seen.add(id)) id += "_"
                g.copy(
                    id = id,
                    name = g.name.trim().ifBlank { "Group ${index + 1}" },
                    color = if (HEX_COLOR.matches(g.color)) g.color else "#F5A524",
                    cues = g.cues.filter { it.timeMs >= 0 }.sortedBy { it.timeMs },
                )
            }
        }

        private fun java.io.InputStream.readNBytesCompat(limit: Int): ByteArray {
            val out = java.io.ByteArrayOutputStream()
            val buf = ByteArray(16 * 1024)
            while (out.size() < limit) {
                val n = read(buf, 0, minOf(buf.size, limit - out.size()))
                if (n < 0) break
                out.write(buf, 0, n)
            }
            return out.toByteArray()
        }
        private val TAKE_NUMBER = Regex("""take_(\d+)\.wav$""")

        fun now(): String = Instant.now().truncatedTo(ChronoUnit.SECONDS).toString()

        fun newId(): String = java.util.UUID.randomUUID().toString().replace("-", "").take(12)

        fun safeFileName(name: String): String =
            name.trim().replace(Regex("""[^\w\-. ]+"""), "_").trim('.', ' ').ifBlank { "foleyrec" }.take(60)
    }
}
