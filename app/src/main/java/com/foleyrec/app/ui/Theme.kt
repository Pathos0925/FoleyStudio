package com.foleyrec.app.ui

import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.path
import androidx.compose.ui.unit.dp

val RecRed = Color(0xFFE5484D)
val TakeTeal = Color(0xFF3DD6C3)
val Ink = Color(0xFF101114)
val Panel = Color(0xFF1A1C21)
val PanelHigh = Color(0xFF262930)

/** Always dark: this is a tool you use while staring at footage. */
private val Colors = darkColorScheme(
    primary = TakeTeal,
    onPrimary = Color(0xFF00201C),
    primaryContainer = Color(0xFF12453F),
    onPrimaryContainer = Color(0xFFB4F4EA),
    secondary = Color(0xFFB9C4D6),
    onSecondary = Color(0xFF1B2433),
    secondaryContainer = PanelHigh,
    onSecondaryContainer = Color(0xFFE3E6EC),
    error = RecRed,
    background = Ink,
    onBackground = Color(0xFFE8E9EC),
    surface = Ink,
    onSurface = Color(0xFFE8E9EC),
    surfaceVariant = PanelHigh,
    onSurfaceVariant = Color(0xFFA9AEB8),
    surfaceContainer = Panel,
    surfaceContainerLow = Panel,
    surfaceContainerHigh = PanelHigh,
    surfaceContainerHighest = PanelHigh,
    outline = Color(0xFF4A4F5A),
    outlineVariant = Color(0xFF30343C),
)

@Composable
fun FoleyTheme(content: @Composable () -> Unit) {
    MaterialTheme(colorScheme = Colors) {
        // The Surface sets the default text/icon colour; without it bare Text draws black.
        Surface(modifier = Modifier.fillMaxSize(), color = Colors.background, contentColor = Colors.onBackground, content = content)
    }
}

/** The two transport glyphs the core icon set lacks. */
object AppIcons {
    val Pause: ImageVector by lazy {
        ImageVector.Builder("Pause", 24.dp, 24.dp, 24f, 24f).apply {
            path(fill = SolidColor(Color.Black)) {
                moveTo(6f, 5f); horizontalLineTo(10f); verticalLineTo(19f); horizontalLineTo(6f); close()
                moveTo(14f, 5f); horizontalLineTo(18f); verticalLineTo(19f); horizontalLineTo(14f); close()
            }
        }.build()
    }
}
