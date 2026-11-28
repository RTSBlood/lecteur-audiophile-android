package fr.audiophile.lecteur.ui.components

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.AnimationVector1D
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedback
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.LocalPinnableContainer
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** Aucune version reçue pour l'instant. */
private val AUCUNE_VERSION = Any()

/**
 * Glisser-déposer dans une liste paresseuse, saisie par une poignée.
 *
 * Les données ne changent pas pendant le geste : seul l'affichage est permuté
 * ([source]) et le déplacement est envoyé une seule fois, au dépôt
 * (`onDeplacer(depart, arrivee)`, positions dans les données). La permutation
 * reste appliquée jusqu'à l'arrivée de la liste modifiée (nouvelle `version`) :
 * l'élément déposé ne revient jamais en arrière à l'écran. Les éléments sont
 * repérés par leur position, ce qui convient aux listes lues par pages comme
 * la file d'attente (des milliers de morceaux) : rien n'est copié.
 *
 * Près du bord de la liste, celle-ci défile d'elle-même pour amener l'élément
 * loin de son point de départ ; l'emplacement où le geste a commencé reste
 * composé ([MaintienGeste]) pour que le geste ne soit pas interrompu.
 */
@Stable
class EtatReorganisation internal constructor(
    private val liste: LazyListState,
    private val scope: CoroutineScope,
    private val haptique: HapticFeedback,
    private val zoneDefilement: Float,
    private val vitesseMax: Float,
) {
    internal var onDeplacer: (Int, Int) -> Unit = { _, _ -> }
    internal var longueur: Int = 0

    /** Position (dans les données) de l'élément saisi ; `null` hors geste. */
    var depart by mutableStateOf<Int?>(null)
        private set

    /** Emplacement où l'élément saisi est affiché pendant le geste. */
    private var cible by mutableIntStateOf(-1)
    private var deplacementDoigt by mutableFloatStateOf(0f)
    private var hautDepart = 0f
    private var hauteur = 0f
    private var attente by mutableStateOf<Pair<Int, Int>?>(null)
    private var version: Any? = AUCUNE_VERSION
    private val glissements = mutableStateMapOf<Int, Animatable<Float, AnimationVector1D>>()
    private var defilement: Job? = null

    /** Un élément est-il en cours de déplacement ? */
    val actif: Boolean get() = depart != null

    /** Position dans les données de l'élément affiché à l'emplacement `i`. */
    fun source(i: Int): Int {
        val d = depart
        val p = attente
        val (a, b) = when {
            d != null -> d to cible
            p != null -> p
            else -> return i
        }
        return when {
            i == b -> a
            a < b && i >= a && i < b -> i + 1
            b < a && i > b && i <= a -> i - 1
            else -> i
        }
    }

    /** L'emplacement `i` affiche-t-il l'élément tenu par le doigt ? */
    fun estSaisi(i: Int): Boolean = depart != null && i == cible

    /** Décalage vertical (px) de l'emplacement `i` : suit le doigt, ou glisse vers sa place. */
    fun translation(i: Int): Float {
        if (depart != null && i == cible) {
            val info = liste.layoutInfo.visibleItemsInfo.firstOrNull { it.index == i } ?: return 0f
            return hautDepart + deplacementDoigt - info.offset
        }
        return glissements[i]?.value ?: 0f
    }

    internal fun commencer(i: Int) {
        if (attente != null || depart != null || i !in 0 until longueur) return
        val info = liste.layoutInfo.visibleItemsInfo.firstOrNull { it.index == i } ?: return
        hautDepart = info.offset.toFloat()
        hauteur = info.size.toFloat()
        deplacementDoigt = 0f
        cible = i
        depart = i
        haptique.performHapticFeedback(HapticFeedbackType.LongPress)
        defilement = scope.launch { defilerAuxBords() }
    }

    internal fun glisser(dy: Float) {
        if (depart == null) return
        deplacementDoigt += dy
        majCible()
    }

    internal fun deposer() {
        val a = depart ?: return
        val b = cible
        val reste = translation(b)
        defilement?.cancel()
        if (a != b) {
            val deplacement = a to b
            attente = deplacement
            onDeplacer(a, b)
            // Garde-fou : si la liste modifiée n'arrive pas (déplacement
            // refusé), l'affichage revient à l'ordre réel.
            scope.launch {
                delay(3_000)
                if (attente === deplacement) attente = null
            }
        }
        depart = null
        animer(b, reste)
    }

    internal fun annuler() {
        defilement?.cancel()
        depart = null
    }

    /** Nouvelle version de la liste : fin de la permutation provisoire. */
    internal fun nouvelleVersion(v: Any?) {
        if (v == version) return
        val premiere = version === AUCUNE_VERSION
        version = v
        if (premiere) return
        attente = null
        // Liste modifiée ailleurs pendant le geste : les positions ne sont plus sûres.
        if (depart != null) annuler()
    }

    private fun majCible() {
        if (depart == null || longueur == 0) return
        val centre = hautDepart + deplacementDoigt + hauteur / 2f
        val sous = liste.layoutInfo.visibleItemsInfo
            .firstOrNull { centre >= it.offset && centre < it.offset + it.size } ?: return
        val nouvelle = sous.index.coerceIn(0, longueur - 1)
        val ancienne = cible
        if (nouvelle == ancienne) return
        // Les éléments croisés glissent d'un cran vers la place libérée.
        if (nouvelle > ancienne) {
            for (s in ancienne until nouvelle) animer(s, (glissements[s + 1]?.value ?: 0f) + hauteur)
        } else {
            for (s in ancienne downTo nouvelle + 1) animer(s, (glissements[s - 1]?.value ?: 0f) - hauteur)
        }
        cible = nouvelle
        haptique.performHapticFeedback(HapticFeedbackType.TextHandleMove)
    }

    private fun animer(emplacement: Int, depuis: Float) {
        if (depuis == 0f) {
            glissements.remove(emplacement)
            return
        }
        val a = Animatable(depuis)
        glissements[emplacement] = a
        scope.launch {
            a.animateTo(0f, spring(stiffness = Spring.StiffnessMediumLow))
            if (glissements[emplacement] === a) glissements.remove(emplacement)
        }
    }

    /** Défilement automatique quand l'élément tenu approche d'un bord de la liste. */
    private suspend fun defilerAuxBords() {
        while (depart != null) {
            withFrameNanos { }
            val info = liste.layoutInfo
            val haut = hautDepart + deplacementDoigt
            val bas = haut + hauteur
            val debut = info.viewportStartOffset + zoneDefilement
            val fin = info.viewportEndOffset - zoneDefilement
            val force = when {
                haut < debut -> -((debut - haut) / zoneDefilement).coerceIn(0f, 1f)
                bas > fin -> ((bas - fin) / zoneDefilement).coerceIn(0f, 1f)
                else -> 0f
            }
            if (force != 0f) {
                liste.scrollBy(force * vitesseMax)
                majCible()
            }
        }
    }
}

/**
 * État de réorganisation d'une liste de `longueur` éléments. `version`
 * change quand les données ont été modifiées (file d'attente, playlist).
 */
@Composable
fun rememberEtatReorganisation(
    liste: LazyListState,
    longueur: Int,
    version: Any?,
    onDeplacer: (Int, Int) -> Unit,
): EtatReorganisation {
    val scope = rememberCoroutineScope()
    val haptique = LocalHapticFeedback.current
    val densite = LocalDensity.current
    val etat = remember(liste) {
        with(densite) { EtatReorganisation(liste, scope, haptique, 64.dp.toPx(), 14.dp.toPx()) }
    }
    SideEffect {
        etat.onDeplacer = onDeplacer
        etat.longueur = longueur
    }
    LaunchedEffect(etat, version) { etat.nouvelleVersion(version) }
    return etat
}

/** Emplacement `i` : passe au premier plan quand il est tenu, glisse vers sa nouvelle place sinon. */
fun Modifier.emplacementReorganisable(etat: EtatReorganisation, i: Int): Modifier =
    this
        .zIndex(if (etat.estSaisi(i)) 1f else 0f)
        .graphicsLayer { translationY = etat.translation(i) }

/** Poignée de l'emplacement `i` : le geste commence dès que le doigt glisse dessus. */
fun Modifier.poigneeReorganisation(etat: EtatReorganisation, i: Int): Modifier =
    pointerInput(etat, i) {
        detectDragGestures(
            onDragStart = { etat.commencer(i) },
            onDragEnd = { etat.deposer() },
            onDragCancel = { etat.annuler() },
        ) { change, delta ->
            change.consume()
            etat.glisser(delta.y)
        }
    }

/**
 * À placer dans chaque emplacement : celui où le geste a commencé reste
 * composé même s'il sort de l'écran pendant le défilement automatique
 * (sinon le geste serait interrompu).
 */
@Composable
fun MaintienGeste(etat: EtatReorganisation, i: Int) {
    val conteneur = LocalPinnableContainer.current
    val origine = etat.depart == i
    DisposableEffect(origine, conteneur) {
        val maintien = if (origine) conteneur?.pin() else null
        onDispose { maintien?.release() }
    }
}
