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
) {
    companion object {
        const val FORMAT = "foleyrec"
        const val VERSION = 1
    }
}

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
