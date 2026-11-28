package com.foleyrec.app.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.foleyrec.app.data.Project
import com.foleyrec.app.data.ShownCue
import kotlin.math.ceil

/** How much of the future / past the cue lane shows. */
private const val LANE_AHEAD_MS = 3000f
private const val LANE_BEHIND_MS = 600f

/** The countdown ring appears this long before a cue... */
const val CUE_COUNTDOWN_MS = 1000L

/** ...and the "now!" flash lasts this long after it. */
private const val CUE_FLASH_MS = 160L

fun cueColor(hex: String): Color = try {
    Color(android.graphics.Color.parseColor(hex))
} catch (_: IllegalArgumentException) {
    Color(0xFFF5A524)
}

/**
 * The playhead to draw with. Parked, it is simply the player position; rolling, it is
 * re-estimated on every display frame so things that move with the video glide instead of
 * stepping at the 60 Hz tick.
 */
@Composable
fun smoothPlayhead(vm: EditorViewModel, rolling: Boolean): Long {
    val parked by vm.positionMs.collectAsStateWithLifecycle()
    var live by remember { mutableLongStateOf(parked) }
    LaunchedEffect(rolling) {
        if (rolling) {
            while (true) withFrameNanos { live = vm.playheadAt(it) }
        }
    }
    return if (rolling) live else parked
}

/**
 * A strip of the next few seconds. Cue markers slide right-to-left and the event happens the
 * instant a marker reaches the fixed white line - so you can see it coming.
 */
@Composable
fun CueLane(vm: EditorViewModel, ui: EditorUi, cues: List<ShownCue>, modifier: Modifier = Modifier) {
    val now = smoothPlayhead(vm, ui.isPlaying)
    val measurer = rememberTextMeasurer()
    val laneColor = MaterialTheme.colorScheme.surfaceContainer
    val gridColor = MaterialTheme.colorScheme.outlineVariant
    val labelStyle = TextStyle(fontSize = 11.sp, fontWeight = FontWeight.Medium, color = Color.White)

    Canvas(
        modifier
            .fillMaxWidth()
            .height(46.dp)
            .semantics { contentDescription = "Upcoming cues" },
    ) {
        val w = size.width
        val h = size.height
        val pxPerMs = w / (LANE_AHEAD_MS + LANE_BEHIND_MS)
        val nowX = LANE_BEHIND_MS * pxPerMs
        fun x(ms: Long): Float = nowX + (ms - now) * pxPerMs

        drawRoundRect(laneColor, size = size, cornerRadius = CornerRadius(8.dp.toPx()))
        clipRect {
            // What is left of the line has already happened.
            drawRect(Color.Black.copy(alpha = 0.28f), size = Size(nowX, h))

            // Half-second grid that travels with the video: the motion shows speed at a glance.
            val firstTick = ((now - LANE_BEHIND_MS.toLong()) / 500) * 500
            var tick = firstTick
            while (tick <= now + LANE_AHEAD_MS.toLong()) {
                if (tick >= 0) {
                    val whole = tick % 1000 == 0L
                    val tx = x(tick)
                    drawLine(
                        gridColor.copy(alpha = if (whole) 1f else 0.5f),
                        Offset(tx, if (whole) h * 0.62f else h * 0.78f),
                        Offset(tx, h),
                        strokeWidth = 1.dp.toPx(),
                    )
                }
                tick += 500
            }

            var flash: Color? = null
            val bar = 5.dp.toPx()
            for (cue in cues) {
                val dt = cue.timeMs - now
                if (dt < -LANE_BEHIND_MS || dt > LANE_AHEAD_MS) continue
                val color = cueColor(cue.color)
                val passed = dt < 0
                val cx = x(cue.timeMs)
                drawRoundRect(
                    color.copy(alpha = if (passed) 0.35f else 1f),
                    topLeft = Offset(cx - bar / 2, 0f),
                    size = Size(bar, h),
                    cornerRadius = CornerRadius(bar / 2),
                )
                if (!passed) {
                    val text = measurer.measure(cue.label, labelStyle, overflow = TextOverflow.Clip, maxLines = 1)
                    drawText(text, topLeft = Offset(cx + bar, 3.dp.toPx()))
                }
                if (dt <= 0 && dt > -CUE_FLASH_MS) flash = color
            }

            // The line the markers hit. It lights up in the cue's colour at the moment of the event.
            flash?.let { drawRect(it.copy(alpha = 0.55f), topLeft = Offset(nowX - 9.dp.toPx(), 0f), size = Size(18.dp.toPx(), h)) }
            drawLine(Color.White, Offset(nowX, 0f), Offset(nowX, h), strokeWidth = 2.dp.toPx())
            val t = 5.dp.toPx()
            drawPath(
                Path().apply {
                    moveTo(nowX - t, 0f); lineTo(nowX + t, 0f); lineTo(nowX, t); close()
                    moveTo(nowX - t, h); lineTo(nowX + t, h); lineTo(nowX, h - t); close()
                },
                Color.White,
            )
        }
    }
}

/**
 * Sits over a corner of the picture, where it can be seen without looking away from the
 * action: in the last second before a cue a ring empties and counts 3-2-1, then flashes.
 */
@Composable
fun CueCountdown(vm: EditorViewModel, ui: EditorUi, cues: List<ShownCue>, modifier: Modifier = Modifier) {
    val now = smoothPlayhead(vm, ui.isPlaying)
    // Nearest cue that is either inside the countdown window or still flashing.
    val measurer = rememberTextMeasurer()
    val cue = cues.firstOrNull { it.timeMs - now in -CUE_FLASH_MS..CUE_COUNTDOWN_MS } ?: return
    val dt = cue.timeMs - now
    val color = cueColor(cue.color)

    Canvas(modifier.size(64.dp).semantics { contentDescription = "Cue countdown" }) {
        val r = size.minDimension / 2
        val stroke = 7.dp.toPx()
        if (dt <= 0) {
            drawCircle(color, radius = r)
            return@Canvas
        }
        drawCircle(Color.Black.copy(alpha = 0.6f), radius = r)
        val inset = stroke / 2 + 2.dp.toPx()
        drawArc(
            color = color,
            startAngle = -90f,
            sweepAngle = 360f * dt / CUE_COUNTDOWN_MS,
            useCenter = false,
            topLeft = Offset(inset, inset),
            size = Size(size.width - inset * 2, size.height - inset * 2),
            style = Stroke(width = stroke, cap = StrokeCap.Round),
        )
        val digit = ceil(dt * 3.0 / CUE_COUNTDOWN_MS).toInt().coerceIn(1, 3).toString()
        val text = measurer.measure(digit, TextStyle(fontSize = 26.sp, fontWeight = FontWeight.Bold, color = Color.White))
        drawText(text, topLeft = Offset((size.width - text.size.width) / 2, (size.height - text.size.height) / 2))
    }
}

/** Chooses which cue group the lane follows. */
@Composable
fun CueGroupPicker(project: Project, enabled: Boolean, onPick: (String) -> Unit, modifier: Modifier = Modifier) {
    var open by remember { mutableStateOf(false) }
    val current = project.cueGroups.firstOrNull { it.id == project.cueView }
    val label = when {
        project.cueView == Project.CUES_HIDDEN -> "Cues off"
        current != null -> current.name
        else -> "All cues"
    }
    Box(modifier) {
        FilledTonalButton(
            onClick = { open = true },
            enabled = enabled,
            contentPadding = PaddingValues(horizontal = 12.dp),
            modifier = Modifier.height(40.dp).semantics { contentDescription = "Cue group: $label" },
        ) {
            if (current != null) {
                Canvas(Modifier.size(10.dp)) { drawCircle(cueColor(current.color)) }
                Text("  ")
            }
            Text(label, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            DropdownMenuItem(text = { Text("All cues") }, onClick = {
                open = false
                onPick(Project.CUES_ALL)
            })
            for (group in project.cueGroups) {
                DropdownMenuItem(
                    text = {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Canvas(Modifier.size(10.dp)) { drawCircle(cueColor(group.color)) }
                            Text("  ${group.name}  (${group.cues.size})")
                        }
                    },
                    onClick = {
                        open = false
                        onPick(group.id)
                    },
                )
            }
            DropdownMenuItem(text = { Text("Cues off") }, onClick = {
                open = false
                onPick(Project.CUES_HIDDEN)
            })
        }
    }
}
