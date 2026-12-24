package fr.audiophile.lecteur.ui.components

import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.remember
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.navigation.NavBackStackEntry
import androidx.navigation.NavController
import androidx.navigation.NavHostController

val LocalNav = compositionLocalOf<NavHostController> { error("Navigation absente") }

/**
 * Ferme `ecran`, seulement s'il est encore l'écran courant. L'écran quitté
 * reste tactile pendant l'animation : un second appui, ou une fermeture
 * automatique au même moment, retirerait l'écran précédent, jusqu'à ne plus
 * rien afficher.
 */
fun NavController.fermer(ecran: NavBackStackEntry) {
    if (currentBackStackEntry?.id == ecran.id && previousBackStackEntry != null) popBackStack()
}

/** Action « retour » de l'écran qui l'appelle (voir [fermer]). */
@Composable
fun rememberRetour(): () -> Unit {
    val nav = LocalNav.current
    // Dans un NavHost, le propriétaire du cycle de vie est l'écran lui-même.
    val ecran = LocalLifecycleOwner.current as? NavBackStackEntry
    return remember(nav, ecran) { { (ecran ?: nav.currentBackStackEntry)?.let { nav.fermer(it) } } }
}
