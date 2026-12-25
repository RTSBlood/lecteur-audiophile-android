package fr.audiophile.lecteur.ui.lecture

import fr.audiophile.lecteur.R
import fr.audiophile.lecteur.tr
import android.content.Context
import android.os.Build
import android.os.SystemClock
import android.view.Display
import android.view.View
import android.view.accessibility.AccessibilityManager
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.FullscreenExit
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.SkipNext
import androidx.compose.material.icons.rounded.SkipPrevious
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.key
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameMillis
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import fr.audiophile.lecteur.core.ArtSize
import fr.audiophile.lecteur.core.BurnInProtection
import fr.audiophile.lecteur.core.LyricLine
import fr.audiophile.lecteur.core.LyricsData
import fr.audiophile.lecteur.core.PlaybackStatus
import fr.audiophile.lecteur.core.TrackInfo
import fr.audiophile.lecteur.engine.Moteur
import fr.audiophile.lecteur.ui.EtatAffichage
import fr.audiophile.lecteur.ui.components.Pochette
import fr.audiophile.lecteur.ui.components.EffetVisible
import fr.audiophile.lecteur.ui.components.activite
import fr.audiophile.lecteur.ui.components.formatDuree
import kotlinx.coroutines.delay
import java.util.Date
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.roundToInt
import kotlin.math.sin
import kotlin.random.Random

/** Teintes du mode OLED : gris atténués, moins de lumière (et d'usure) qu'un blanc pur. */
private class Teintes(val principal: Color, val doux: Color, val piste: Color, val pochette: Float)

private val TEINTES = Teintes(Color(0xFFB4B4B4), Color(0xFF7A7A7A), Color(0xFF242424), 0.55f)

/** Protection renforcée : gris environ 25 % plus sombres, pochette plus atténuée. */
private val TEINTES_SOMBRES = Teintes(Color(0xFF8C8C8C), Color(0xFF5C5C5C), Color(0xFF1A1A1A), 0.35f)

/** Protection renforcée : commandes masquées après ce délai sans toucher. */
private const val COMMANDES_MASQUEES_APRES_MS = 10_000L

/** Délai après une pause au-delà duquel l'écran peut de nouveau s'éteindre. */
private const val ALLUME_APRES_PAUSE_MS = 5 * 60_000L

/** Intervalle entre deux décalages anti-marquage (un décalage aussi à chaque morceau). */
private const val DECALAGE_MS = 2 * 60_000L

/**
 * Mode OLED : écran de lecture minimal sur fond noir pur. Sur une dalle
 * OLED, un pixel noir est éteint ; seuls le texte, la barre et les commandes,
 * en gris atténués, consomment.
 *
 * - l'écran reste allumé pendant la lecture, et 5 minutes après une pause
 *   (minuterie de mise en veille, fin de la file) ;
 * - les barres système sont masquées (balayer depuis un bord pour les revoir) ;
 * - fréquence d'image (Réglages › Mode OLED) : limitée par défaut à une image
 *   par seconde — l'interface ne se redessine qu'au rythme choisi, à chaque
 *   minute pour l'heure et au changement de ligne des paroles, et la fenêtre
 *   demande la fréquence d'écran la plus basse qui suffit ; sans limite, la
 *   fréquence du téléphone et un défilement fluide ;
 * - la barre de progression se touche ou se glisse pour changer de position
 *   (désactivable) ;
 * - contre le marquage (usure inégale des pixels allumés pendant des heures) :
 *   protection légère, le contenu se décale de 2 dp au plus à chaque morceau
 *   et toutes les deux minutes et reste centré (l'encoche de la caméra est
 *   compensée des deux côtés) ; ou renforcée, le contenu dérive lentement et
 *   en continu (16 dp au plus), sans image supplémentaire, les commandes
 *   disparaissent après 10 s sans toucher (un toucher les rappelle ; jamais
 *   avec TalkBack) et les gris sont plus sombres.
 */
@Composable
fun EcranOled(onFermer: () -> Unit) {
    val etat by Moteur.etat.collectAsState()
    val t = etat?.current
    if (t == null) {
        LaunchedEffect(Unit) { onFermer() }
        return
    }
    val reglages by Moteur.affichage.collectAsState()
    val joue = etat?.status == PlaybackStatus.LECTURE || etat?.status == PlaybackStatus.CHARGEMENT
    // `null` : fréquence d'image du téléphone (aucune limite).
    val cadence = reglages?.let { r -> if (r.oledLimitFrameRate) r.oledFrameRate.toInt().coerceIn(1, 60) else null }
    // Pendant un glissement dans la barre, l'affichage suit le doigt sans limite.
    var interaction by remember { mutableStateOf(false) }
    AffichageSobre(joue, cadence, interaction)
    DisposableEffect(Unit) {
        EtatAffichage.oledActif = true
        onDispose { EtatAffichage.oledActif = false }
    }

    // Paroles du morceau courant (un état par morceau : pas de reste du précédent).
    val paroles = remember(t.id, t.path) { mutableStateOf<LyricsData?>(null) }
    val avecParoles = reglages?.oledLyrics == true
    LaunchedEffect(t.id, t.path, avecParoles) {
        paroles.value = if (avecParoles) Moteur.lire<LyricsData?>(null) { lyrics(t) } else null
    }
    val lignes = paroles.value?.takeIf { it.synced }?.lines.orEmpty()
    val debuts = remember(lignes) { lignes.map { it.startMs } }
    val uid = etat?.currentUid
    val position = positionOled(joue, uid, etat?.positionMs, debuts, cadence)
    val duree = (etat?.durationMs ?: t.durationMs).coerceAtLeast(1L)

    val protection = reglages?.oledBurnIn ?: BurnInProtection.LEGERE
    val renforcee = protection == BurnInProtection.RENFORCEE
    val teintes = if (renforcee) TEINTES_SOMBRES else TEINTES

    // Protection légère : 2 dp au plus, à chaque changement de morceau (masqué
    // par le changement de titre) et toutes les deux minutes. Centré à l'entrée.
    val pas = with(LocalDensity.current) { 1.dp.roundToPx() }
    val uidEntree = remember { uid }
    var decalage by remember { mutableStateOf(IntOffset.Zero) }
    EffetVisible(protection, uid, pas) {
        if (protection != BurnInProtection.LEGERE) {
            decalage = IntOffset.Zero
            return@EffetVisible
        }
        fun nouveau() = IntOffset(Random.nextInt(-2, 3) * pas, Random.nextInt(-2, 3) * pas)
        if (uid != uidEntree) decalage = nouveau()
        while (true) {
            delay(DECALAGE_MS)
            decalage = nouveau()
        }
    }

    // Protection renforcée : commandes masquées après 10 s sans toucher ; un
    // toucher n'importe où les rappelle (sans rien déclencher). Jamais avec
    // TalkBack, qui doit pouvoir les atteindre.
    val ctx = LocalContext.current
    val lecteurEcran = remember(ctx) {
        (ctx.getSystemService(Context.ACCESSIBILITY_SERVICE) as? AccessibilityManager)?.isTouchExplorationEnabled == true
    }
    val masquage = renforcee && !lecteurEcran
    var commandesVisibles by remember { mutableStateOf(true) }
    var interactions by remember { mutableIntStateOf(0) }
    LaunchedEffect(masquage, interactions) {
        commandesVisibles = true
        if (!masquage) return@LaunchedEffect
        delay(COMMANDES_MASQUEES_APRES_MS)
        commandesVisibles = false
    }

    // Encoche de la caméra compensée des deux côtés : le contenu évite la
    // caméra et reste au centre exact de l'écran.
    val densite = LocalDensity.current
    val sens = LocalLayoutDirection.current
    val encoche = WindowInsets.displayCutout
    val margeH = with(densite) { maxOf(encoche.getLeft(densite, sens), encoche.getRight(densite, sens)).toDp() }
    val margeV = with(densite) { maxOf(encoche.getTop(densite), encoche.getBottom(densite)).toDp() }

    BoxWithConstraints(
        Modifier
            .fillMaxSize()
            .background(Color.Black)
            // Tout contact avec l'écran relance le délai de masquage des commandes.
            .pointerInput(masquage) {
                if (!masquage) return@pointerInput
                awaitPointerEventScope {
                    while (true) {
                        awaitPointerEvent(PointerEventPass.Initial)
                        interactions++
                    }
                }
            },
    ) {
        val r = reglages ?: return@BoxWithConstraints
        val paysage = maxWidth > maxHeight
        val amplitude = with(densite) { minOf(16.dp, minOf(maxWidth, maxHeight) * 0.04f).toPx() }
        Column(
            Modifier
                .fillMaxSize()
                .offset {
                    // Relire la position abonne le placement aux images déjà
                    // produites : la dérive avance avec elles, sans en ajouter.
                    if (renforcee && position.value >= 0L) derive(SystemClock.elapsedRealtime(), amplitude) else decalage
                }
                .padding(horizontal = 24.dp + margeH, vertical = 12.dp + margeV),
        ) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                IconButton(onClick = onFermer, modifier = Modifier.alpha(if (commandesVisibles) 1f else 0f)) {
                    Icon(Icons.Rounded.FullscreenExit, tr(R.string.exit_oled), tint = teintes.doux)
                }
                Spacer(Modifier.weight(1f))
                if (r.oledClock) {
                    val heure by heureActuelle()
                    Text(heure, style = MaterialTheme.typography.titleLarge, color = teintes.doux)
                }
                Spacer(Modifier.weight(1f))
                // Équilibre le bouton de sortie : l'heure reste centrée.
                Spacer(Modifier.size(48.dp))
            }
            Box(
                Modifier
                    .weight(1f)
                    .fillMaxWidth(),
                contentAlignment = Alignment.Center,
            ) {
                val infos: @Composable () -> Unit = {
                    InfosOled(
                        t = t,
                        uid = uid,
                        lignes = lignes,
                        position = position,
                        duree = duree,
                        joue = joue,
                        afficherParoles = r.oledLyrics,
                        recherche = r.oledSeek,
                        teintes = teintes,
                        commandesVisibles = commandesVisibles,
                        onInteraction = { interaction = it },
                    )
                }
                when {
                    r.oledArtwork && paysage -> Row(verticalAlignment = Alignment.CenterVertically) {
                        PochetteOled(
                            t,
                            teintes,
                            Modifier
                                .fillMaxHeight(0.75f)
                                .aspectRatio(1f, matchHeightConstraintsFirst = true),
                        )
                        Spacer(Modifier.width(32.dp))
                        Box(Modifier.weight(1f, fill = false)) { infos() }
                    }
                    r.oledArtwork -> Column(horizontalAlignment = Alignment.CenterHorizontally) {
                        PochetteOled(t, teintes, Modifier.size(200.dp))
                        Spacer(Modifier.height(28.dp))
                        infos()
                    }
                    else -> infos()
                }
            }
        }
        // Commandes masquées : le premier toucher les rappelle seulement.
        if (!commandesVisibles) {
            Box(
                Modifier
                    .fillMaxSize()
                    .pointerInput(Unit) { detectTapGestures { interactions++ } },
            )
        }
    }
}

/**
 * Dérive lente de la protection renforcée : courbe de Lissajous de
 * ± `amplitude` px, parcourue en 7 et 11 minutes. Moins d'un pixel par
 * seconde : le mouvement ne se voit pas, mais au fil des minutes chaque
 * contour passe sur des pixels différents.
 */
private fun derive(maintenantMs: Long, amplitude: Float): IntOffset {
    val t = maintenantMs / 1_000.0
    val x = amplitude * sin(2.0 * PI * t / 420.0)
    val y = amplitude * sin(2.0 * PI * t / 660.0 + 1.3)
    return IntOffset(x.roundToInt(), y.roundToInt())
}

/** Pochette réduite et atténuée (option du mode OLED). */
@Composable
private fun PochetteOled(t: TrackInfo, teintes: Teintes, modifier: Modifier) {
    Pochette(
        t.artKey,
        modifier.alpha(teintes.pochette),
        taille = ArtSize.GRANDE,
        forme = RoundedCornerShape(12.dp),
        description = tr(R.string.artwork_of, t.title),
    )
}

@Composable
private fun InfosOled(
    t: TrackInfo,
    uid: ULong?,
    lignes: List<LyricLine>,
    position: State<Long>,
    duree: Long,
    joue: Boolean,
    afficherParoles: Boolean,
    recherche: Boolean,
    teintes: Teintes,
    commandesVisibles: Boolean,
    onInteraction: (Boolean) -> Unit,
) {
    val pos = position.value.coerceIn(0L, duree)
    Column(
        Modifier.widthIn(max = 560.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text(
            t.title,
            style = MaterialTheme.typography.headlineSmall,
            color = teintes.principal,
            textAlign = TextAlign.Center,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
        Spacer(Modifier.height(4.dp))
        Text(
            listOf(t.artist.ifEmpty { tr(R.string.unknown_artist) }, t.album).filter { it.isNotEmpty() }.joinToString(" — "),
            style = MaterialTheme.typography.bodyLarge,
            color = teintes.doux,
            textAlign = TextAlign.Center,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        if (afficherParoles) {
            // Place réservée même sans paroles : la mise en page ne saute pas
            // d'un morceau à l'autre. Ligne en cours : dernière ligne commencée.
            val i = lignes.indexOfLast { it.startMs <= pos }
            Spacer(Modifier.height(20.dp))
            Text(
                if (i >= 0) lignes[i].text.ifEmpty { "♪" } else "",
                style = MaterialTheme.typography.titleMedium,
                color = teintes.principal,
                textAlign = TextAlign.Center,
                minLines = 2,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.fillMaxWidth(),
            )
        }
        Spacer(Modifier.height(if (recherche) 12.dp else 24.dp))
        // Une barre par morceau : un glissement commencé sur le précédent est
        // abandonné au lieu de rester figé ou de s'appliquer au nouveau.
        key(uid) { BarreOled(pos, duree, recherche, teintes, onInteraction) }
        Spacer(Modifier.height(16.dp))
        // Masquées par la protection renforcée : invisibles, mais leur place
        // est gardée (rien ne bouge quand elles reviennent).
        Row(
            Modifier.alpha(if (commandesVisibles) 1f else 0f),
            horizontalArrangement = Arrangement.spacedBy(28.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            IconButton(onClick = { Moteur.commander { previous() } }, modifier = Modifier.size(56.dp)) {
                Icon(Icons.Rounded.SkipPrevious, tr(R.string.prev_track), Modifier.size(34.dp), tint = teintes.principal)
            }
            IconButton(
                onClick = { Moteur.commander { toggle() } },
                modifier = Modifier
                    .size(72.dp)
                    .border(1.dp, teintes.piste, CircleShape),
            ) {
                Icon(
                    if (joue) Icons.Rounded.Pause else Icons.Rounded.PlayArrow,
                    if (joue) tr(R.string.pause) else tr(R.string.play),
                    Modifier.size(44.dp),
                    tint = teintes.principal,
                )
            }
            IconButton(onClick = { Moteur.commander { next() } }, modifier = Modifier.size(56.dp)) {
                Icon(Icons.Rounded.SkipNext, tr(R.string.next_track), Modifier.size(34.dp), tint = teintes.principal)
            }
        }
    }
}

/**
 * Barre de progression fine. Avec `recherche`, toucher ou glisser le long de
 * la barre change de position : un repère suit le doigt avec le temps visé,
 * et la position n'est envoyée qu'au relâchement. Après un déplacement, le
 * temps visé reste affiché jusqu'à ce que l'horloge l'ait rejoint.
 */
@Composable
private fun BarreOled(position: Long, duree: Long, recherche: Boolean, teintes: Teintes, onInteraction: (Boolean) -> Unit) {
    var glisse by remember { mutableStateOf<Float?>(null) }
    var cible by remember { mutableStateOf<Long?>(null) }
    val dureeActuelle by rememberUpdatedState(duree)
    val interagir by rememberUpdatedState(onInteraction)
    DisposableEffect(Unit) { onDispose { if (glisse != null) interagir(false) } }
    LaunchedEffect(position) {
        cible?.let { c -> if (abs(position - c) < 1_500L) cible = null }
    }
    LaunchedEffect(cible) {
        if (cible != null) {
            delay(2_000L)
            cible = null
        }
    }
    val affiche = (glisse?.let { (it * duree).toLong() } ?: cible ?: position).coerceIn(0L, duree)
    val fraction = affiche.toFloat() / duree

    fun aller(v: Float) {
        val t = (v.coerceIn(0f, 1f) * dureeActuelle).toLong()
        cible = t
        Moteur.commander { seek(t) }
    }

    val geste = if (recherche) {
        Modifier
            .pointerInput(Unit) { detectTapGestures { o -> aller(o.x / size.width) } }
            .pointerInput(Unit) {
                detectHorizontalDragGestures(
                    onDragStart = { o ->
                        glisse = (o.x / size.width).coerceIn(0f, 1f)
                        interagir(true)
                    },
                    onDragEnd = {
                        glisse?.let { aller(it) }
                        glisse = null
                        interagir(false)
                    },
                    onDragCancel = {
                        glisse = null
                        interagir(false)
                    },
                ) { change, _ ->
                    change.consume()
                    glisse = (change.position.x / size.width).coerceIn(0f, 1f)
                }
            }
    } else {
        Modifier
    }
    Column(Modifier.fillMaxWidth()) {
        BoxWithConstraints(
            Modifier
                .fillMaxWidth()
                // Zone tactile haute, trait fin : la barre reste discrète.
                .height(if (recherche) 32.dp else 3.dp)
                .then(geste)
                .semantics {
                    contentDescription = tr(R.string.position_in_track)
                    stateDescription = tr(R.string.position_of, formatDuree(affiche), formatDuree(duree))
                    progressBarRangeInfo = ProgressBarRangeInfo(fraction, 0f..1f)
                    if (recherche) {
                        setProgress(tr(R.string.change_position)) { v ->
                            aller(v)
                            true
                        }
                    }
                },
            contentAlignment = Alignment.CenterStart,
        ) {
            Box(
                Modifier
                    .fillMaxWidth()
                    .height(3.dp)
                    .background(teintes.piste, RoundedCornerShape(50)),
            ) {
                Box(
                    Modifier
                        .fillMaxWidth(fraction)
                        .fillMaxHeight()
                        .background(if (glisse != null) teintes.principal else teintes.doux, RoundedCornerShape(50)),
                )
            }
            if (glisse != null) {
                Box(
                    Modifier
                        .offset(x = maxWidth * fraction - 7.dp)
                        .size(14.dp)
                        .background(teintes.principal, CircleShape),
                )
            }
        }
        Spacer(Modifier.height(if (recherche) 0.dp else 6.dp))
        Row(Modifier.fillMaxWidth()) {
            Text(formatDuree(affiche), style = MaterialTheme.typography.bodySmall, color = teintes.doux)
            Spacer(Modifier.weight(1f))
            Text("-" + formatDuree(duree - affiche), style = MaterialTheme.typography.bodySmall, color = teintes.doux)
        }
    }
}

/**
 * Position lue dans l'horloge unique de Rust, seulement quand l'affichage doit
 * changer. Avec une `cadence` (images par seconde), le prochain réveil tombe à
 * la prochaine image prévue, ou au début de la prochaine ligne de paroles si
 * elle arrive avant ; entre deux réveils, aucune image n'est produite. Sans
 * cadence, la position suit chaque image de l'écran, comme dans le lecteur.
 */
@Composable
private fun positionOled(joue: Boolean, uid: ULong?, repere: Long?, debuts: List<Long>, cadence: Int?): State<Long> {
    val pos = remember { mutableLongStateOf(Moteur.positionMs()) }
    EffetVisible(joue, uid, repere, debuts, cadence) {
        pos.longValue = Moteur.positionMs()
        while (joue) {
            if (cadence == null) {
                withFrameMillis { }
                pos.longValue = Moteur.positionMs()
                continue
            }
            val p = Moteur.positionMs()
            pos.longValue = p
            val periode = 1_000L / cadence
            var attente = periode - Math.floorMod(p, periode)
            val i = debuts.binarySearch(p).let { if (it >= 0) it + 1 else -it - 1 }
            if (i < debuts.size) attente = minOf(attente, debuts[i] - p)
            // Petite marge : le réveil tombe juste après le changement.
            delay(attente.coerceAtLeast(10L) + 3L)
        }
    }
    return pos
}

/** Heure actuelle (format 12 ou 24 h du système), mise à jour à chaque minute. */
@Composable
private fun heureActuelle(): State<String> {
    val ctx = LocalContext.current
    val format = remember(ctx) { android.text.format.DateFormat.getTimeFormat(ctx) }
    val heure = remember(format) { mutableStateOf(format.format(Date())) }
    EffetVisible(format) {
        while (true) {
            heure.value = format.format(Date())
            delay(60_000L - System.currentTimeMillis() % 60_000L + 50L)
        }
    }
    return heure
}

/**
 * Réglages de la fenêtre pendant le mode OLED, rétablis en le quittant :
 * écran maintenu allumé et, si la fréquence d'image est limitée, mode
 * d'affichage le plus lent qui suffit, fréquence demandée à Android 15 et
 * pas d'accélération au toucher. Sans limite, rien n'est imposé : le
 * téléphone garde sa fréquence par défaut. (Les barres système sont masquées
 * par `PleinEcranFenetre`, qui suit `EtatAffichage.oledActif`.)
 */
@Composable
private fun AffichageSobre(joue: Boolean, cadence: Int?, interaction: Boolean) {
    val vue = LocalView.current
    var allume by remember { mutableStateOf(true) }
    LaunchedEffect(joue) {
        if (joue) {
            allume = true
        } else {
            delay(ALLUME_APRES_PAUSE_MS)
            allume = false
        }
    }
    DisposableEffect(vue, allume) {
        vue.keepScreenOn = allume
        onDispose { vue.keepScreenOn = false }
    }
    DisposableEffect(vue, cadence) {
        val fenetre = vue.context.activite()?.window
        if (cadence == null || fenetre == null) return@DisposableEffect onDispose { }
        val modeAvant = fenetre.attributes.preferredDisplayModeId
        val boostAvant = if (Build.VERSION.SDK_INT >= 35) fenetre.attributes.frameRateBoostOnTouchEnabled else null
        val mode = vue.display?.let { modePourCadence(it, cadence) }
        fenetre.attributes = fenetre.attributes.also { a ->
            if (mode != null) a.preferredDisplayModeId = mode.modeId
            if (Build.VERSION.SDK_INT >= 35) a.frameRateBoostOnTouchEnabled = false
        }
        onDispose {
            fenetre.attributes = fenetre.attributes.also { a ->
                a.preferredDisplayModeId = modeAvant
                if (Build.VERSION.SDK_INT >= 35 && boostAvant != null) a.frameRateBoostOnTouchEnabled = boostAvant
            }
        }
    }
    if (Build.VERSION.SDK_INT >= 35) {
        DisposableEffect(vue, cadence, interaction) {
            vue.requestedFrameRate = when {
                cadence == null -> View.REQUESTED_FRAME_RATE_CATEGORY_DEFAULT
                interaction -> View.REQUESTED_FRAME_RATE_CATEGORY_HIGH
                else -> cadence.toFloat()
            }
            onDispose { vue.requestedFrameRate = View.REQUESTED_FRAME_RATE_CATEGORY_DEFAULT }
        }
    }
}

/** Modes de l'écran à sa définition actuelle. */
private fun modesEcran(d: Display): List<Display.Mode> {
    val actuel = d.mode
    return d.supportedModes.filter { it.physicalWidth == actuel.physicalWidth && it.physicalHeight == actuel.physicalHeight }
}

/**
 * Mode d'affichage le plus lent qui suffit pour `cadence` images par seconde
 * (60 Hz plutôt que 120 Hz pour 1 à 60 images par seconde sur la plupart des
 * téléphones).
 */
internal fun modePourCadence(d: Display, cadence: Int): Display.Mode? {
    val modes = modesEcran(d)
    return modes.filter { it.refreshRate >= cadence - 0.5f }.minByOrNull { it.refreshRate }
        ?: modes.maxByOrNull { it.refreshRate }
}

/** Fréquences (Hz, arrondies) annoncées par l'écran à sa définition actuelle. */
internal fun frequencesAnnoncees(d: Display): List<Int> =
    modesEcran(d).map { it.refreshRate.roundToInt() }.distinct().sorted()

/** Fréquences extrêmes (Hz) proposées par l'écran à sa définition actuelle. */
internal fun frequencesEcran(d: Display): Pair<Float, Float>? {
    val f = modesEcran(d).map { it.refreshRate }
    return if (f.isEmpty()) null else f.min() to f.max()
}
