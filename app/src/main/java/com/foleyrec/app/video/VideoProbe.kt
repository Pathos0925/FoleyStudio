package com.foleyrec.app.video

import android.content.Context
import android.media.MediaExtractor
import android.media.MediaFormat
import android.media.MediaMetadataRetriever
import android.net.Uri
import android.os.Build
import android.provider.OpenableColumns
import com.foleyrec.app.util.Timecode

data class VideoProbe(
    val fileName: String,
    val durationMs: Long,
    val fps: Double,
    val width: Int,
    val height: Int,
) {
    companion object {
        const val DEFAULT_FPS = 24.0

        /** Reads what we need from the container. Throws if [uri] is not a readable video. */
        fun probe(context: Context, uri: Uri): VideoProbe {
            var trackDurationUs = 0L
            var containerFps = 0.0
            var width = 0
            var height = 0
            var foundVideo = false

            val extractor = MediaExtractor()
            try {
                extractor.setDataSource(context, uri, null)
                for (i in 0 until extractor.trackCount) {
                    val format = extractor.getTrackFormat(i)
                    val mime = format.getString(MediaFormat.KEY_MIME) ?: continue
                    if (!mime.startsWith("video/")) continue
                    foundVideo = true
                    if (format.containsKey(MediaFormat.KEY_DURATION)) trackDurationUs = format.getLong(MediaFormat.KEY_DURATION)
                    if (format.containsKey(MediaFormat.KEY_WIDTH)) width = format.getInteger(MediaFormat.KEY_WIDTH)
                    if (format.containsKey(MediaFormat.KEY_HEIGHT)) height = format.getInteger(MediaFormat.KEY_HEIGHT)
                    if (format.containsKey(MediaFormat.KEY_FRAME_RATE)) {
                        containerFps = try {
                            format.getInteger(MediaFormat.KEY_FRAME_RATE).toDouble()
                        } catch (_: ClassCastException) {
                            format.getFloat(MediaFormat.KEY_FRAME_RATE).toDouble()
                        }
                    }
                    break
                }
            } finally {
                extractor.release()
            }
            require(foundVideo) { "No video track found" }

            var durationMs = trackDurationUs / 1000
            var frameCount = 0L
            val retriever = MediaMetadataRetriever()
            try {
                retriever.setDataSource(context, uri)
                if (durationMs <= 0) {
                    durationMs = retriever.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION)?.toLongOrNull() ?: 0
                }
                if (Build.VERSION.SDK_INT >= 28) {
                    frameCount = retriever.extractMetadata(MediaMetadataRetriever.METADATA_KEY_VIDEO_FRAME_COUNT)?.toLongOrNull() ?: 0
                }
                // Portrait phone clips are stored sideways with a rotation flag.
                val rotation = retriever.extractMetadata(MediaMetadataRetriever.METADATA_KEY_VIDEO_ROTATION)?.toIntOrNull() ?: 0
                if (rotation == 90 || rotation == 270) {
                    val w = width
                    width = height
                    height = w
                }
            } catch (_: Exception) {
                // Extractor data is enough to carry on.
            } finally {
                retriever.release()
            }

            // frames / video-track duration is exact; the container's own frame-rate field is
            // integer-rounded by Android (23.976 reads as 24), so it is only the fallback.
            val fps = when {
                frameCount > 1 && trackDurationUs > 0 -> Timecode.snapFps(frameCount * 1_000_000.0 / trackDurationUs)
                containerFps > 0 -> Timecode.snapFps(containerFps)
                else -> DEFAULT_FPS
            }

            return VideoProbe(
                fileName = displayName(context, uri),
                durationMs = durationMs,
                fps = fps,
                width = width,
                height = height,
            )
        }

        fun displayName(context: Context, uri: Uri): String {
            if (uri.scheme == "content") {
                try {
                    context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
                        if (c.moveToFirst() && !c.isNull(0)) return c.getString(0)
                    }
                } catch (_: Exception) {
                }
            }
            return uri.lastPathSegment?.substringAfterLast('/') ?: "video"
        }
    }
}
