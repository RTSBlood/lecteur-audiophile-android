package fr.audiophile.lecteur.ui.components

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.LocalConfiguration

/**
 * Paysage sur téléphone : la hauteur ne suffit pas à empiler une grande
 * barre de titre, des onglets et le contenu. Les écrans compactent alors
 * leurs en-têtes (même seuil que l'écran de lecture : moins de 600 dp).
 */
@Composable
fun paysageCompact(): Boolean {
    val c = LocalConfiguration.current
    return c.screenWidthDp > c.screenHeightDp && c.screenHeightDp < 600
}

/** Activité hôte d'un contexte (le contexte de Compose peut être enveloppé). */
tailrec fun Context.activite(): Activity? = when (this) {
    is Activity -> this
    is ContextWrapper -> baseContext.activite()
    else -> null
}
