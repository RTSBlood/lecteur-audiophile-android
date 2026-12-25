package fr.audiophile.lecteur.ui.components

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.withFrameMillis
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import fr.audiophile.lecteur.core.PlaybackStatus
import fr.audiophile.lecteur.engine.Moteur
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay

/**
 * `LaunchedEffect` limité au temps où l'écran est visible : interrompu quand le
 * téléphone est verrouillé ou l'application en arrière-plan, relancé au retour.
 * Pour toute boucle qui ne sert qu'à l'affichage.
 */
@Composable
fun EffetVisible(vararg cles: Any?, bloc: suspend CoroutineScope.() -> Unit) {
    val cycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(cycle, *cles) { cycle.repeatOnLifecycle(Lifecycle.State.STARTED, bloc) }
}

/** Attente la plus courte et la plus longue entre deux lectures de l'horloge. */
private const val ATTENTE_MIN_MS = 16L
private const val ATTENTE_MAX_MS = 1_000L
private const val APRES_PAUSE_MS = 300L

/**
 * Position de lecture, relue dans l'horloge unique de Rust seulement quand
 * l'affichage doit changer. `prochain` reçoit la position et donne le délai
 * (ms) avant le prochain changement visible, ou `null` pour suivre chaque
 * image. L'écran peut ainsi ralentir entre deux changements.
 */
@Composable
fun horlogeLecture(vararg cles: Any?, prochain: (Long) -> Long?): State<Long> {
    val etat by Moteur.etat.collectAsState()
    val pos = remember { mutableLongStateOf(Moteur.positionMs()) }
    val joue = etat?.status == PlaybackStatus.LECTURE
    val attente by rememberUpdatedState(prochain)
    // En pause, un déplacement change `positionMs` et relance l'effet.
    EffetVisible(joue, etat?.currentUid, etat?.positionMs, *cles) {
        while (true) {
            val p = Moteur.positionMs()
            pos.longValue = p
            if (!joue) {
                // Le fondu de pause laisse encore avancer la position un instant.
                delay(APRES_PAUSE_MS)
                pos.longValue = Moteur.positionMs()
                break
            }
            val ms = attente(p)
            if (ms == null) withFrameMillis { } else delay(ms.coerceIn(ATTENTE_MIN_MS, ATTENTE_MAX_MS))
        }
    }
    return pos
}

/**
 * Horloge d'une barre de progression large de `largeurPx` pour un morceau de
 * `dureeMs` : elle avance pixel par pixel, et à chaque seconde du temps écoulé
 * ou restant. Quatre minutes sur un écran de téléphone : moins de dix
 * relectures par seconde, au lieu de cent vingt.
 */
@Composable
fun horlogeBarre(dureeMs: Long, largeurPx: Int): State<Long> {
    val pas = (dureeMs / largeurPx.coerceAtLeast(1)).coerceAtLeast(ATTENTE_MIN_MS)
    return horlogeLecture(pas, dureeMs) { p ->
        minOf(pas - p % pas, 1_000L - p % 1_000L, (dureeMs - p).coerceAtLeast(0) % 1_000L + 1)
    }
}
