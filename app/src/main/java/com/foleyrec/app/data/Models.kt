package com.foleyrec.app.data

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/**
 * The on-disk project file and the exported `foleyrec.json` share this schema
 * (see docs/FORMAT.md). Field names are snake_case because the Blender add-on reads them.
 */
@Serializable
data class Project(
    val format: String = FORMAT,
    val version: Int = VERSION,
    val id: String,
    val name: String,
    @SerialName("created_at") val createdAt: String,
    val video: VideoInfo,
    val takes: List<Take> = emptyList(),
    /** Timing markers made in the PC cue editor (tools/cue_editor), grouped by kind of event. */
    @SerialName("cue_groups") val cueGroups: List<CueGroup> = emptyList(),
    /** Which cues the app shows: [CUES_ALL], [CUES_HIDDEN], or one group's id. */
    @SerialName("cue_view") val cueView: String = CUES_ALL,
) {
    /** Cues currently shown, earliest first, each with the colour of its group. */
    fun visibleCues(): List<ShownCue> {
        if (cueView == CUES_HIDDEN) return emptyList()
        val groups = if (cueView == CUES_ALL) cueGroups else cueGroups.filter { it.id == cueView }
        return groups
            .flatMap { g -> g.cues.map { ShownCue(it.timeMs, it.label.ifBlank { g.name }, g.color) } }
            .sortedBy { it.timeMs }
    }

    companion object {
        const val FORMAT = "foleyrec"
        const val VERSION = 1
        const val CUES_ALL = "*"
        const val CUES_HIDDEN = ""
    }
}

/** A named set of moments in the video, e.g. "Footsteps". */
@Serializable
data class CueGroup(
    val id: String,
    val name: String,
    /** `#RRGGBB` */
    val color: String = "#F5A524",
    val cues: List<Cue> = emptyList(),
)

@Serializable
data class Cue(
    /** Video time of the event. */
    @SerialName("time_ms") val timeMs: Long,
    val label: String = "",
)

data class ShownCue(val timeMs: Long, val label: String, val color: String)

/** The file written by the PC cue editor (`<video>.foleycues.json`). See docs/FORMAT.md. */
@Serializable
data class CueFile(
    val format: String = "",
    val version: Int = 1,
    val video: CueFileVideo? = null,
    val groups: List<CueGroup> = emptyList(),
) {
    companion object {
        const val FORMAT = "foleycues"
    }
}

@Serializable
data class CueFileVideo(
    @SerialName("file_name") val fileName: String = "",
    @SerialName("duration_ms") val durationMs: Long = 0,
    val fps: Double = 0.0,
)

@Serializable
data class VideoInfo(
    @SerialName("file_name") val fileName: String,
    @SerialName("duration_ms") val durationMs: Long,
    /** Frame rate used for frame numbers. Detected on import, user-overridable. */
    val fps: Double,
    val width: Int = 0,
    val height: Int = 0,
    /** Where the video lives on this phone. Blank in exports. */
    @SerialName("device_uri") val deviceUri: String = "",
)

@Serializable
data class Take(
    val id: String,
    val name: String,
    /** Path of the WAV relative to the manifest, always forward slashes. */
    val file: String,
    /** Video time at which sample 0 of the WAV was captured. This is the source of truth. */
    @SerialName("start_ms") val startMs: Long,
    /** [startMs] expressed as a zero-based video frame at [VideoInfo.fps]. */
    @SerialName("start_frame") val startFrame: Int,
    @SerialName("duration_ms") val durationMs: Long,
    /** Manual nudge added to [startMs] when placing the sound. Positive = later. */
    @SerialName("offset_ms") val offsetMs: Int = 0,
    @SerialName("sample_rate") val sampleRate: Int,
    val channels: Int = 1,
    @SerialName("bit_depth") val bitDepth: Int = 16,
    @SerialName("created_at") val createdAt: String,
    val notes: String = "",
    /** Silenced in the app's playback; imported into Blender as a muted speaker. */
    val muted: Boolean = false,
    /**
     * Id of the [CueGroup] this sound belongs to, or blank. Set from the group being followed
     * when it was recorded; in Blender, a group's takes are gathered under one parent object.
     */
    val group: String = "",
) {
    /** Where the sound actually sits on the video timeline. */
    val placedStartMs: Long get() = (startMs + offsetMs).coerceAtLeast(0)
    val placedEndMs: Long get() = placedStartMs + durationMs
}

val FoleyJson = Json {
    prettyPrint = true
    ignoreUnknownKeys = true
    encodeDefaults = true
}
