package fr.audiophile.lecteur.ui.lecture

import fr.audiophile.lecteur.R
import fr.audiophile.lecteur.tr
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.interaction.DragInteraction
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.QueueMusic
import androidx.compose.material.icons.rounded.Album
import androidx.compose.material.icons.rounded.Bedtime
import androidx.compose.material.icons.rounded.Contrast
import androidx.compose.material.icons.rounded.Equalizer
import androidx.compose.material.icons.rounded.Favorite
import androidx.compose.material.icons.rounded.FavoriteBorder
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.Lyrics
import androidx.compose.material.icons.rounded.MoreVert
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Repeat
import androidx.compose.material.icons.rounded.RepeatOne
import androidx.compose.material.icons.rounded.Shuffle
import androidx.compose.material.icons.rounded.SkipNext
import androidx.compose.material.icons.rounded.SkipPrevious
import androidx.compose.material.icons.rounded.Speaker
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.scale
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import fr.audiophile.lecteur.core.ArtPalette
import fr.audiophile.lecteur.core.ArtSize
import fr.audiophile.lecteur.core.AudioBadge
import fr.audiophile.lecteur.core.PlaybackStatus
import fr.audiophile.lecteur.core.RepeatMode
import fr.audiophile.lecteur.engine.CacheFile
import fr.audiophile.lecteur.engine.Moteur
import fr.audiophile.lecteur.engine.elementFile
import fr.audiophile.lecteur.ui.components.Badges
import fr.audiophile.lecteur.ui.components.LocalNav
import fr.audiophile.lecteur.ui.components.Pochette
import fr.audiophile.lecteur.ui.components.horlogeBarre
import fr.audiophile.lecteur.ui.components.Routes
import fr.audiophile.lecteur.ui.components.formatDuree
import kotlinx.coroutines.flow.filterIsInstance
import kotlinx.coroutines.flow.first
import kotlin.math.roundToInt
import androidx.compose.ui.platform.LocalConfiguration

private fun couleur(argb: UInt) = Color(argb.toInt())

/** Luminance du fond au-delà de laquelle le petit texte blanc se lit mal. */
private const val LUMINANCE_MAX = 0.12f

/**
 * Assombrit une couleur, davantage si elle est claire (jaune, rose pâle…), pour
 * garantir la lisibilité du texte blanc.
 */
private fun assombrir(c: Color, f: Float): Color {
    var k = f
    while (true) {
        val r = Color(c.red * k, c.green * k, c.blue * k, 1f)
        if (r.luminance() <= LUMINANCE_MAX) return r
        k *= 0.95f
    }
}

/** Éclaircit une couleur (accent lisible sur fond sombre). */
private fun eclaircir(c: Color, f: Float) =
    Color(c.red + (1f - c.red) * f, c.green + (1f - c.green) * f, c.blue + (1f - c.blue) * f, 1f)

/** Badges de nature (Dolby, DTS, DSD, multicanal) : la qualité figure dans le résumé du format. */
private val BADGES_QUALITE = setOf(AudioBadge.HI_RES_LOSSLESS, AudioBadge.LOSSLESS)

@OptIn(ExperimentalFoundationApi::class, ExperimentalMaterial3Api::class)
@Composable
fun EcranLecture(onFermer: () -> Unit) {
    val nav = LocalNav.current
    val etat by Moteur.etat.collectAsState()
    val etatFile by Moteur.file.collectAsState()
    val signal by Moteur.signal.collectAsState()
    val favoris by Moteur.favoris.collectAsState()
    val haptique = LocalHapticFeedback.current
    val t = etat?.current
    if (t == null) {
        LaunchedEffect(Unit) { onFermer() }
        return
    }

    val palette by produceState<ArtPalette?>(null, t.artKey) {
        value = Moteur.lire(null) { palette(t.artKey) }
    }
    val haut by animateColorAsState(
        palette?.let { assombrir(couleur(it.vibrant), 0.72f) } ?: Color(0xFF2A2440),
        tween(700),
        label = "haut",
    )
    val bas by animateColorAsState(
        palette?.let { assombrir(couleur(it.dark), 0.45f) } ?: Color(0xFF0E0E12),
        tween(700),
        label = "bas",
    )
    val accent by animateColorAsState(
        palette?.let { eclaircir(couleur(it.vibrant), 0.45f) } ?: MaterialTheme.colorScheme.secondary,
        tween(700),
        label = "accent",
    )
    val texte = Color.White

    var paroles by rememberSaveable { mutableStateOf(false) }
    var feuilleFile by remember { mutableStateOf(false) }
    var feuilleSignal by remember { mutableStateOf(false) }
    var minuterie by remember { mutableStateOf(false) }
    var menu by remember { mutableStateOf(false) }

    val joue = etat?.status == PlaybackStatus.LECTURE || etat?.status == PlaybackStatus.CHARGEMENT
    val duree = (etat?.durationMs ?: t.durationMs).coerceAtLeast(1L)
    val favori = t.id in favoris

    // Glisser vers le bas pour réduire le lecteur.
    val decalage = remember { mutableFloatStateOf(0f) }
    val seuil = with(LocalDensity.current) { 140.dp.toPx() }
    val retour by animateFloatAsState(decalage.floatValue, label = "glissement")

    // Blocs de l'écran, disposés en colonne (portrait) ou sur deux volets
    // (paysage : pochette ou paroles à gauche, commandes à droite).
    val entete: @Composable () -> Unit = {
        Row(verticalAlignment = Alignment.CenterVertically) {
            IconButton(onClick = onFermer) { Icon(Icons.Rounded.KeyboardArrowDown, tr(R.string.collapse_player), tint = texte) }
            Column(Modifier.weight(1f), horizontalAlignment = Alignment.CenterHorizontally) {
                Text(tr(R.string.now_playing_caps), style = MaterialTheme.typography.labelSmall, color = texte.copy(alpha = 0.8f))
                Text(
                    t.album,
                    style = MaterialTheme.typography.bodySmall,
                    color = texte,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.clickable(enabled = t.albumKey.isNotEmpty(), onClickLabel = tr(R.string.go_to_album)) {
                        nav.navigate(Routes.album(t.albumKey))
                    },
                )
            }
            Box {
                IconButton(onClick = { menu = true }) { Icon(Icons.Rounded.MoreVert, tr(R.string.more_options), tint = texte) }
                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    if (t.albumKey.isNotEmpty()) {
                        DropdownMenuItem(
                            text = { Text(tr(R.string.go_to_album)) },
                            leadingIcon = { Icon(Icons.Rounded.Album, null) },
                            onClick = {
                                menu = false
                                nav.navigate(Routes.album(t.albumKey))
                            },
                        )
                    }
                    DropdownMenuItem(
                        text = { Text(tr(R.string.equalizer)) },
                        leadingIcon = { Icon(Icons.Rounded.Equalizer, null) },
                        onClick = {
                            menu = false
                            nav.navigate(Routes.EGALISEUR)
                        },
                    )
                    DropdownMenuItem(
                        text = { Text(tr(R.string.sleep_timer)) },
                        leadingIcon = { Icon(Icons.Rounded.Bedtime, null) },
                        onClick = {
                            menu = false
                            minuterie = true
                        },
                    )
                    DropdownMenuItem(
                        text = { Text(tr(R.string.oled_mode)) },
                        leadingIcon = { Icon(Icons.Rounded.Contrast, null) },
                        onClick = {
                            menu = false
                            nav.navigate(Routes.OLED) { launchSingleTop = true }
                        },
                    )
                }
            }
        }
    }
    // Pochettes (balayer pour changer de morceau, glisser vers le bas pour
    // réduire) ou paroles.
    val visuel: @Composable (Modifier, Boolean) -> Unit = { m, paysage ->
        Box(
            m
                .pointerInput(paroles) {
                    if (paroles) return@pointerInput
                    detectVerticalDragGestures(
                        onDragEnd = {
                            if (decalage.floatValue > seuil) onFermer()
                            decalage.floatValue = 0f
                        },
                        onDragCancel = { decalage.floatValue = 0f },
                    ) { change, dy ->
                        change.consume()
                        decalage.floatValue = (decalage.floatValue + dy).coerceAtLeast(0f)
                    }
                },
            contentAlignment = Alignment.Center,
        ) {
            if (paroles) {
                VueParoles(t, texte)
            } else {
                PagerPochettes(
                    index = etat?.queueIndex?.toInt() ?: 0,
                    longueur = etatFile?.length?.toInt() ?: 1,
                    version = etatFile?.version,
                    cleCourante = t.artKey,
                    titre = t.title,
                    joue = joue,
                    paysage = paysage,
                )
            }
        }
    }
    val infos: @Composable () -> Unit = {
        // Titre, artiste, favori
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(
                    t.title,
                    style = MaterialTheme.typography.headlineSmall,
                    color = texte,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    t.artist.ifEmpty { tr(R.string.unknown_artist) },
                    style = MaterialTheme.typography.titleMedium,
                    color = texte.copy(alpha = 0.75f),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.clickable(onClickLabel = tr(R.string.go_to_artist)) {
                        nav.navigate(Routes.artiste(t.albumArtist.ifEmpty { t.artist }.ifEmpty { tr(R.string.unknown_artist) }))
                    },
                )
            }
            if (t.id >= 0) {
                IconButton(onClick = {
                    haptique.performHapticFeedback(HapticFeedbackType.LongPress)
                    Moteur.basculerFavori(t.id, !favori)
                }) {
                    Icon(
                        if (favori) Icons.Rounded.Favorite else Icons.Rounded.FavoriteBorder,
                        if (favori) tr(R.string.remove_favorite) else tr(R.string.add_favorite),
                        tint = if (favori) accent else texte,
                    )
                }
            }
        }

        // Format et qualité du signal
        Row(
            Modifier
                .fillMaxWidth()
                .padding(top = 6.dp)
                .clickable(onClickLabel = tr(R.string.show_signal_path)) { feuilleSignal = true },
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Badges(t.badges.filter { it !in BADGES_QUALITE }, max = 2)
            Text(
                t.formatSummary,
                style = MaterialTheme.typography.bodySmall,
                color = texte.copy(alpha = 0.8f),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            signal?.let { s ->
                val c = couleurQualite(s.quality)
                Text(
                    libelleQualite(s.quality),
                    style = MaterialTheme.typography.labelSmall,
                    color = c,
                    modifier = Modifier
                        .background(c.copy(alpha = 0.15f), RoundedCornerShape(50))
                        .padding(horizontal = 8.dp, vertical = 3.dp),
                )
            }
        }
    }
    val commandes: @Composable () -> Unit = {
        // Commandes
        Row(
            Modifier
                .fillMaxWidth()
                .padding(vertical = 8.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            val aleatoire = etat?.shuffle == true
            IconButton(
                onClick = { Moteur.commander { setShuffle(!aleatoire) } },
                modifier = Modifier.semantics { stateDescription = if (aleatoire) tr(R.string.enabled_f) else tr(R.string.disabled_f) },
            ) {
                Icon(
                    Icons.Rounded.Shuffle,
                    tr(R.string.shuffle),
                    tint = if (aleatoire) accent else texte.copy(alpha = 0.7f),
                )
            }
            IconButton(onClick = { Moteur.commander { previous() } }, modifier = Modifier.size(60.dp)) {
                Icon(Icons.Rounded.SkipPrevious, tr(R.string.prev_track), Modifier.size(40.dp), tint = texte)
            }
            FilledIconButton(
                onClick = {
                    haptique.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                    Moteur.commander { toggle() }
                },
                modifier = Modifier.size(78.dp),
                colors = IconButtonDefaults.filledIconButtonColors(containerColor = texte, contentColor = Color.Black),
            ) {
                Icon(if (joue) Icons.Rounded.Pause else Icons.Rounded.PlayArrow, if (joue) tr(R.string.pause) else tr(R.string.play), Modifier.size(44.dp))
            }
            IconButton(onClick = { Moteur.commander { next() } }, modifier = Modifier.size(60.dp)) {
                Icon(Icons.Rounded.SkipNext, tr(R.string.next_track), Modifier.size(40.dp), tint = texte)
            }
            val rep = etat?.repeat ?: RepeatMode.DESACTIVE
            IconButton(onClick = {
                val suivant = when (rep) {
                    RepeatMode.DESACTIVE -> RepeatMode.TOUT
                    RepeatMode.TOUT -> RepeatMode.UN
                    RepeatMode.UN -> RepeatMode.DESACTIVE
                }
                Moteur.commander { setRepeat(suivant) }
            }) {
                Icon(
                    if (rep == RepeatMode.UN) Icons.Rounded.RepeatOne else Icons.Rounded.Repeat,
                    when (rep) {
                        RepeatMode.DESACTIVE -> tr(R.string.repeat_off)
                        RepeatMode.TOUT -> tr(R.string.repeat_all)
                        RepeatMode.UN -> tr(R.string.repeat_one)
                    },
                    tint = if (rep != RepeatMode.DESACTIVE) accent else texte.copy(alpha = 0.7f),
                )
            }
        }
    }
    val barreBas: @Composable () -> Unit = {
        // Barre inférieure
        Row(
            Modifier
                .fillMaxWidth()
                .padding(bottom = 12.dp),
            horizontalArrangement = Arrangement.SpaceAround,
        ) {
            IconButton(onClick = { paroles = !paroles }) {
                Icon(
                    Icons.Rounded.Lyrics,
                    if (paroles) tr(R.string.hide_lyrics) else tr(R.string.show_lyrics),
                    tint = if (paroles) accent else texte.copy(alpha = 0.8f),
                )
            }
            IconButton(onClick = { feuilleSignal = true }) {
                Icon(Icons.Rounded.Speaker, tr(R.string.signal_path_output), tint = texte.copy(alpha = 0.8f))
            }
            val actif = etat?.sleepTimerEndMs != null || etat?.sleepEndOfTrack == true
            IconButton(onClick = { minuterie = true }) {
                Icon(
                    Icons.Rounded.Bedtime,
                    if (actif) tr(R.string.sleep_timer_active) else tr(R.string.sleep_timer),
                    tint = if (actif) accent else texte.copy(alpha = 0.8f),
                )
            }
            IconButton(onClick = { nav.navigate(Routes.OLED) { launchSingleTop = true } }) {
                Icon(Icons.Rounded.Contrast, tr(R.string.oled_mode_desc), tint = texte.copy(alpha = 0.8f))
            }
            IconButton(onClick = { feuilleFile = true }) {
                Icon(Icons.AutoMirrored.Rounded.QueueMusic, tr(R.string.queue), tint = texte.copy(alpha = 0.8f))
            }
        }
    }

    BoxWithConstraints(
        Modifier
            .fillMaxSize()
            .background(Brush.verticalGradient(listOf(haut, bas, Color.Black)))
            .offset { IntOffset(0, retour.roundToInt().coerceAtLeast(0)) },
    ) {
        // Paysage sur téléphone : la hauteur ne suffit pas à empiler la
        // pochette et les commandes.
        val paysage = maxWidth > maxHeight && maxHeight < 600.dp
        if (paysage) {
            Row(
                Modifier
                    .fillMaxSize()
                    .padding(horizontal = 24.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                visuel(
                    Modifier
                        .weight(0.45f)
                        .fillMaxHeight(),
                    true,
                )
                Spacer(Modifier.width(24.dp))
                Box(
                    Modifier
                        .weight(0.55f)
                        .fillMaxHeight(),
                    contentAlignment = Alignment.Center,
                ) {
                    // Défilement de secours sur les écrans très bas : les
                    // commandes principales restent visibles sinon.
                    Column(Modifier.verticalScroll(rememberScrollState())) {
                        entete()
                        infos()
                        BarreProgression(duree, etat?.currentUid, texte, accent)
                        commandes()
                        barreBas()
                    }
                }
            }
        } else {
            Column(
                Modifier
                    .fillMaxSize()
                    .padding(horizontal = 24.dp),
            ) {
                entete()
                visuel(
                    Modifier
                        .weight(1f)
                        .fillMaxWidth(),
                    false,
                )
                Spacer(Modifier.height(16.dp))
                infos()
                BarreProgression(duree, etat?.currentUid, texte, accent)
                commandes()
                barreBas()
            }
        }
    }

    if (feuilleFile) FeuilleFile { feuilleFile = false }
    if (feuilleSignal) FeuilleSignal { feuilleSignal = false }
    if (minuterie) DialogueMinuterie { minuterie = false }
}

/** Balayage des pochettes en cours. */
private class Balayage {
    /** Défilement lancé par l'écran pour suivre la lecture, et non par un geste. */
    var automatique = false

    /** Morceau en cours au début du geste. */
    var depart: ULong? = null
}

/**
 * Pochettes de la file : balayer pour passer au morceau précédent ou
 * suivant. Les pages sont chargées à la demande (fenêtre de la file) : une
 * file de 10 000 morceaux ne charge que les pochettes visibles.
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun PagerPochettes(
    index: Int,
    longueur: Int,
    version: ULong?,
    cleCourante: String,
    titre: String,
    joue: Boolean,
    paysage: Boolean,
) {
    val pages = longueur.coerceAtLeast(1)
    val pager = rememberPagerState(initialPage = index.coerceIn(0, pages - 1)) { pages }
    val balayage = remember { Balayage() }
    // Geste annulé (le morceau a changé pendant le balayage) : se réaligner.
    var realigner by remember { mutableIntStateOf(0) }
    LaunchedEffect(index, pages, realigner) {
        if (index !in 0 until pages) return@LaunchedEffect
        // Un geste en cours se termine d'abord.
        snapshotFlow { pager.isScrollInProgress }.first { !it }
        if (pager.currentPage != index) {
            balayage.automatique = true
            if (kotlin.math.abs(pager.currentPage - index) > 3) pager.scrollToPage(index) else pager.animateScrollToPage(index)
        }
    }
    LaunchedEffect(pager) {
        // Le doigt reprend la main sur un défilement automatique.
        pager.interactionSource.interactions.filterIsInstance<DragInteraction.Start>().collect {
            balayage.automatique = false
            balayage.depart = Moteur.etat.value?.currentUid
        }
    }
    LaunchedEffect(pager) {
        snapshotFlow { pager.isScrollInProgress to pager.settledPage }.collect { (defile, cible) ->
            val e = Moteur.etat.value ?: return@collect
            if (defile) {
                if (balayage.depart == null) balayage.depart = e.currentUid
                return@collect
            }
            val valable = !balayage.automatique && balayage.depart != null && balayage.depart == e.currentUid
            balayage.automatique = false
            balayage.depart = null
            val actuel = e.queueIndex?.toInt() ?: return@collect
            if (cible == actuel) return@collect
            if (!valable) {
                realigner++
                return@collect
            }
            // Dans les deux sens : une lecture en pause reste en pause.
            val uid = CacheFile.element(cible)?.uid ?: return@collect
            Moteur.commander { jumpTo(uid, true) }
        }
    }
    val echelle by animateFloatAsState(if (joue) 1f else 0.86f, tween(350), label = "echelle")
    // En paysage, la pochette carrée est limitée par la hauteur disponible.
    HorizontalPager(
        state = pager,
        contentPadding = PaddingValues(horizontal = 0.dp),
        beyondViewportPageCount = 1,
        modifier = if (paysage) Modifier.fillMaxSize() else Modifier.fillMaxWidth(),
        key = { it },
    ) { p ->
        val element by elementFile(p, version)
        val cle = if (p == index) cleCourante else element?.track?.artKey
        Box(if (paysage) Modifier.fillMaxSize() else Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
            Pochette(
                cle,
                Modifier
                    .then(if (paysage) Modifier.fillMaxHeight() else Modifier.fillMaxWidth())
                    .aspectRatio(1f, matchHeightConstraintsFirst = paysage)
                    .scale(if (p == index) echelle else 0.86f)
                    .shadow(24.dp, RoundedCornerShape(14.dp)),
                taille = ArtSize.GRANDE,
                forme = RoundedCornerShape(14.dp),
                description = if (p == index) tr(R.string.artwork_of, titre) else element?.track?.let { tr(R.string.artwork_of, it.title) },
            )
        }
    }
}

/**
 * Barre de recherche de précision avec aperçu du temps visé. Seul ce
 * composant est recomposé quand la position avance d'un pixel.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun BarreProgression(duree: Long, uid: ULong?, texte: Color, accent: Color) {
    var glisse by remember { mutableStateOf<Float?>(null) }
    // Morceau visé par le geste : si un autre commence avant le relâchement, le
    // geste est abandonné au lieu de s'appliquer au nouveau.
    var vise by remember { mutableStateOf<ULong?>(null) }
    LaunchedEffect(uid) { glisse = null }
    val ecran = LocalConfiguration.current.screenWidthDp
    val pos by horlogeBarre(duree, with(LocalDensity.current) { ecran.dp.roundToPx() })
    val valeur = glisse ?: (pos.toFloat() / duree).coerceIn(0f, 1f)
    val affiche = glisse?.let { (it * duree).toLong() } ?: pos
    BoxWithConstraints(Modifier.fillMaxWidth().padding(top = 8.dp)) {
        val largeur = maxWidth
        Column {
            Box(Modifier.fillMaxWidth().height(28.dp)) {
                androidx.compose.animation.AnimatedVisibility(
                    visible = glisse != null,
                    enter = fadeIn(),
                    exit = fadeOut(),
                    modifier = Modifier.graphicsLayer {
                        val x = (largeur.toPx() - 64.dp.toPx()) * valeur
                        translationX = x
                    },
                ) {
                    Text(
                        formatDuree(affiche),
                        style = MaterialTheme.typography.labelLarge,
                        color = Color.Black,
                        modifier = Modifier
                            .width(64.dp)
                            .background(texte, RoundedCornerShape(50))
                            .padding(vertical = 3.dp),
                        textAlign = androidx.compose.ui.text.style.TextAlign.Center,
                    )
                }
            }
            Slider(
                value = valeur,
                onValueChange = {
                    if (vise == null) vise = uid
                    if (vise == uid) glisse = it
                },
                onValueChangeFinished = {
                    val v = glisse
                    if (v != null && vise == uid && uid == Moteur.etat.value?.currentUid) {
                        Moteur.commander { seek((v * duree).toLong()) }
                    }
                    glisse = null
                    vise = null
                },
                colors = SliderDefaults.colors(
                    thumbColor = texte,
                    activeTrackColor = accent,
                    inactiveTrackColor = texte.copy(alpha = 0.25f),
                ),
                modifier = Modifier.semantics {
                    contentDescription = tr(R.string.position_in_track)
                    stateDescription = tr(R.string.position_of, formatDuree(affiche), formatDuree(duree))
                },
            )
            Row {
                Text(formatDuree(affiche), style = MaterialTheme.typography.bodySmall, color = texte.copy(alpha = 0.7f))
                Spacer(Modifier.weight(1f))
                Text("-" + formatDuree((duree - affiche).coerceAtLeast(0)), style = MaterialTheme.typography.bodySmall, color = texte.copy(alpha = 0.7f))
            }
        }
    }
}
