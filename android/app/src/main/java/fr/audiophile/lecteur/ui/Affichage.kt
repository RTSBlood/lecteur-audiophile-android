package fr.audiophile.lecteur.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.window.DialogWindowProvider
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import fr.audiophile.lecteur.engine.Moteur
import fr.audiophile.lecteur.ui.components.activite

/** État d'affichage partagé par toute l'application. */
object EtatAffichage {
    /** L'écran OLED est affiché : barres système masquées, quel que soit le réglage « Plein écran ». */
    var oledActif by mutableStateOf(false)
}

/**
 * Plein écran (Réglages › Affichage) et mode OLED : masque les barres d'état
 * et de navigation de la fenêtre qui affiche ce composant. À placer à la
 * racine de l'application et dans chaque feuille du bas : une feuille a sa
 * propre fenêtre, qui ferait sinon réapparaître les barres. Balayer depuis
 * un bord les montre un instant.
 */
@Composable
fun PleinEcranFenetre() {
    val reglages by Moteur.affichage.collectAsState()
    val masquer = reglages?.fullScreen == true || EtatAffichage.oledActif
    val vue = LocalView.current
    DisposableEffect(vue, masquer) {
        val fenetre = (vue.parent as? DialogWindowProvider)?.window ?: vue.context.activite()?.window
        if (fenetre != null) {
            val controleur = WindowCompat.getInsetsController(fenetre, fenetre.decorView)
            if (masquer) {
                controleur.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
                controleur.hide(WindowInsetsCompat.Type.systemBars())
            } else {
                controleur.show(WindowInsetsCompat.Type.systemBars())
            }
        }
        onDispose { }
    }
}
