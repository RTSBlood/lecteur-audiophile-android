package fr.audiophile.lecteur.ui.theme

import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp

val Violet = Color(0xFFB79CFF)
val Ambre = Color(0xFFFFC56E)
val FondSombre = Color(0xFF0E0E12)
val SurfaceSombre = Color(0xFF18171E)

/** Couleurs des badges audio. */
object CouleursBadges {
    val HiRes = Color(0xFFFFC56E)
    val Lossless = Color(0xFF9AD0FF)
    val Dolby = Color(0xFFE6E6E6)
    val Dts = Color(0xFFFF8A65)
    val Dsd = Color(0xFFA5D6A7)
    val Multicanal = Color(0xFFCE93D8)
}

private val Sombre = darkColorScheme(
    primary = Violet,
    onPrimary = Color(0xFF1E0F4A),
    primaryContainer = Color(0xFF3B2A7A),
    onPrimaryContainer = Color(0xFFE6DEFF),
    secondary = Ambre,
    onSecondary = Color(0xFF3A2500),
    secondaryContainer = Color(0xFF4A3510),
    onSecondaryContainer = Color(0xFFFFE2B8),
    tertiary = Color(0xFF8FD3C9),
    onTertiary = Color(0xFF00382F),
    background = FondSombre,
    onBackground = Color(0xFFECE9F2),
    surface = FondSombre,
    onSurface = Color(0xFFECE9F2),
    surfaceVariant = SurfaceSombre,
    onSurfaceVariant = Color(0xFFBDB8C8),
    surfaceContainerLowest = Color(0xFF09090C),
    surfaceContainerLow = Color(0xFF131218),
    surfaceContainer = SurfaceSombre,
    surfaceContainerHigh = Color(0xFF221F2A),
    surfaceContainerHighest = Color(0xFF2C2935),
    outline = Color(0xFF7D7889),
    outlineVariant = Color(0xFF3A3644),
    error = Color(0xFFFFB4AB),
    onError = Color(0xFF690005),
    inverseSurface = Color(0xFFE6E1EC),
    inverseOnSurface = Color(0xFF2F2D35),
    scrim = Color.Black,
)

private val Clair = lightColorScheme(
    primary = Color(0xFF5B3FC4),
    secondary = Color(0xFF8A5A00),
)

private val Typo = Typography(
    headlineLarge = TextStyle(fontWeight = FontWeight.Bold, fontSize = 30.sp, lineHeight = 36.sp, letterSpacing = (-0.5).sp),
    headlineMedium = TextStyle(fontWeight = FontWeight.Bold, fontSize = 26.sp, lineHeight = 32.sp),
    headlineSmall = TextStyle(fontWeight = FontWeight.Bold, fontSize = 22.sp, lineHeight = 28.sp),
    titleLarge = TextStyle(fontWeight = FontWeight.SemiBold, fontSize = 20.sp, lineHeight = 26.sp),
    titleMedium = TextStyle(fontWeight = FontWeight.SemiBold, fontSize = 16.sp, lineHeight = 22.sp),
    titleSmall = TextStyle(fontWeight = FontWeight.SemiBold, fontSize = 14.sp, lineHeight = 20.sp),
    bodyLarge = TextStyle(fontSize = 16.sp, lineHeight = 22.sp),
    bodyMedium = TextStyle(fontSize = 14.sp, lineHeight = 20.sp),
    bodySmall = TextStyle(fontSize = 12.sp, lineHeight = 16.sp),
    labelLarge = TextStyle(fontWeight = FontWeight.SemiBold, fontSize = 14.sp, lineHeight = 20.sp),
    labelMedium = TextStyle(fontWeight = FontWeight.SemiBold, fontSize = 12.sp, lineHeight = 16.sp),
    labelSmall = TextStyle(fontWeight = FontWeight.SemiBold, fontSize = 10.sp, lineHeight = 14.sp, letterSpacing = 0.4.sp),
)

@Composable
fun LecteurTheme(
    sombre: Boolean = isSystemInDarkTheme(),
    couleursDynamiques: Boolean = false,
    content: @Composable () -> Unit,
) {
    val ctx = LocalContext.current
    val scheme: ColorScheme = when {
        couleursDynamiques && Build.VERSION.SDK_INT >= 31 ->
            if (sombre) dynamicDarkColorScheme(ctx) else dynamicLightColorScheme(ctx)
        sombre -> Sombre
        else -> Clair
    }
    MaterialTheme(colorScheme = scheme, typography = Typo, content = content)
}
