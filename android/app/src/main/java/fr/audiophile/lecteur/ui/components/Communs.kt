package fr.audiophile.lecteur.ui.components

import fr.audiophile.lecteur.R
import fr.audiophile.lecteur.tr
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Favorite
import androidx.compose.material.icons.rounded.GraphicEq
import androidx.compose.material.icons.rounded.MoreVert
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import fr.audiophile.lecteur.core.AudioBadge
import fr.audiophile.lecteur.core.TrackInfo
import fr.audiophile.lecteur.engine.EtatAnalyse
import fr.audiophile.lecteur.engine.Moteur
import fr.audiophile.lecteur.ui.theme.CouleursBadges
import kotlinx.coroutines.delay

fun couleurBadge(b: AudioBadge): Color = when (b) {
    AudioBadge.HI_RES_LOSSLESS -> CouleursBadges.HiRes
    AudioBadge.LOSSLESS -> CouleursBadges.Lossless
    AudioBadge.DOLBY_ATMOS, AudioBadge.DOLBY_AUDIO -> CouleursBadges.Dolby
    AudioBadge.DTS_X, AudioBadge.DTS -> CouleursBadges.Dts
    AudioBadge.DSD -> CouleursBadges.Dsd
    AudioBadge.MULTICANAL -> CouleursBadges.Multicanal
}

@Composable
fun Badge(b: AudioBadge, modifier: Modifier = Modifier) {
    val c = couleurBadge(b)
    Text(
        libelleBadge(b),
        style = MaterialTheme.typography.labelSmall,
        color = c,
        maxLines = 1,
        modifier = modifier
            .border(1.dp, c.copy(alpha = 0.7f), RoundedCornerShape(4.dp))
            .padding(horizontal = 5.dp, vertical = 1.dp),
    )
}

/** Étiquettes de qualité ; celle qui ne tient pas passe à la ligne au lieu d'être coupée. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun Badges(badges: List<AudioBadge>, modifier: Modifier = Modifier, max: Int = 3) {
    if (badges.isEmpty()) return
    FlowRow(
        modifier,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
        verticalArrangement = Arrangement.spacedBy(3.dp),
    ) {
        badges.take(max).forEach { Badge(it) }
    }
}

@Composable
fun TitreSection(texte: String, modifier: Modifier = Modifier, action: (@Composable () -> Unit)? = null) {
    Row(
        modifier
            .fillMaxWidth()
            .padding(start = MargeEcran, end = 8.dp, top = 20.dp, bottom = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(texte, style = MaterialTheme.typography.titleLarge, modifier = Modifier.weight(1f))
        action?.invoke()
    }
}

@Composable
fun EtatVide(
    icone: ImageVector,
    titre: String,
    texte: String,
    modifier: Modifier = Modifier,
    action: String? = null,
    onAction: () -> Unit = {},
) {
    Column(
        modifier
            .fillMaxSize()
            .padding(32.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        Box(
            Modifier
                .size(88.dp)
                .background(MaterialTheme.colorScheme.primary.copy(alpha = 0.12f), CircleShape),
            contentAlignment = Alignment.Center,
        ) {
            Icon(icone, null, Modifier.size(44.dp), tint = MaterialTheme.colorScheme.primary)
        }
        Spacer(Modifier.height(20.dp))
        Text(titre, style = MaterialTheme.typography.titleLarge, textAlign = TextAlign.Center)
        Spacer(Modifier.height(8.dp))
        Text(
            texte,
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
        )
        if (action != null) {
            Spacer(Modifier.height(20.dp))
            FilledTonalButton(onClick = onAction) { Text(action) }
        }
    }
}

/**
 * Attente d'une liste : rien d'abord (le plus souvent quelques centièmes de
 * seconde), puis une roue si elle tarde.
 */
@Composable
fun Chargement(modifier: Modifier = Modifier) {
    var visible by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        delay(400)
        visible = true
    }
    Box(modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        if (visible) CircularProgressIndicator()
    }
}

/**
 * Liste de la bibliothèque sans aucun élément. Au début de la première analyse,
 * dire que les morceaux arrivent plutôt que « Aucun morceau ».
 */
@Composable
fun BibliothequeVide(
    icone: ImageVector,
    titre: String,
    texte: String,
    action: String? = null,
    onAction: () -> Unit = {},
) {
    val analyse by Moteur.analyse.collectAsState()
    if (analyse is EtatAnalyse.EnCours) {
        EtatVide(icone, tr(R.string.library_scanning), tr(R.string.library_scanning_text))
    } else {
        EtatVide(icone, titre, texte, action = action, onAction = onAction)
    }
}

/** Ligne de morceau avec pochette, badges et menu. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun LigneMorceau(
    t: TrackInfo,
    enCours: Boolean,
    onClick: () -> Unit,
    onMenu: () -> Unit,
    modifier: Modifier = Modifier,
    favori: Boolean = t.favorite,
    numero: String? = null,
    afficherPochette: Boolean = true,
) {
    val haptique = LocalHapticFeedback.current
    Row(
        modifier
            .fillMaxWidth()
            .heightIn(min = 64.dp)
            .combinedClickable(
                onClick = onClick,
                onClickLabel = tr(R.string.play),
                onLongClick = appuiLong(haptique, onMenu),
                onLongClickLabel = tr(R.string.track_options),
            )
            .padding(start = MargeEcran, end = 4.dp, top = 6.dp, bottom = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        when {
            numero != null -> Box(Modifier.width(36.dp), contentAlignment = Alignment.CenterStart) {
                if (enCours) Icon(Icons.Rounded.GraphicEq, tr(R.string.now_playing_short), tint = MaterialTheme.colorScheme.primary)
                else Text(numero, color = MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodyMedium)
            }
            afficherPochette -> {
                Box {
                    Pochette(t.artKey, Modifier.size(48.dp))
                    if (enCours) {
                        Box(
                            Modifier
                                .size(48.dp)
                                .background(Color.Black.copy(alpha = 0.65f), MaterialTheme.shapes.small),
                            contentAlignment = Alignment.Center,
                        ) { Icon(Icons.Rounded.GraphicEq, tr(R.string.now_playing_short), tint = MaterialTheme.colorScheme.primary) }
                    }
                }
                Spacer(Modifier.width(12.dp))
            }
        }
        Column(Modifier.weight(1f)) {
            Text(
                t.title,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                style = MaterialTheme.typography.bodyLarge,
                fontWeight = if (enCours) FontWeight.SemiBold else FontWeight.Normal,
                color = if (enCours) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface,
            )
            Row(verticalAlignment = Alignment.CenterVertically) {
                if (favori) {
                    Icon(Icons.Rounded.Favorite, tr(R.string.favorite), Modifier.size(12.dp), tint = MaterialTheme.colorScheme.secondary)
                    Spacer(Modifier.width(4.dp))
                }
                Text(
                    listOf(t.artist.ifEmpty { tr(R.string.unknown_artist) }, t.album).filter { it.isNotEmpty() }.joinToString(" · "),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.weight(1f, fill = false),
                )
            }
            if (t.badges.isNotEmpty()) {
                Spacer(Modifier.height(3.dp))
                Badges(t.badges, max = 2)
            }
        }
        Text(
            formatDuree(t.durationMs),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 6.dp),
        )
        IconButton(onClick = onMenu) { Icon(Icons.Rounded.MoreVert, tr(R.string.more_options)) }
    }
}

/** Largeur de la barre alphabétique, à réserver à droite de la liste. */
val LARGEUR_ALPHABET = 28.dp

/**
 * Barre alphabétique de défilement rapide : glisser ou toucher une lettre
 * fait défiler la liste jusqu'à la première entrée correspondante. Si la
 * hauteur ne suffit pas (paysage), une lettre sur deux ou trois est écrite ;
 * toutes restent accessibles au toucher.
 */
@Composable
fun BarreAlphabetique(
    lettres: List<String>,
    onLettre: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    if (lettres.isEmpty()) return
    var active by remember { mutableStateOf<String?>(null) }
    val choisir by rememberUpdatedState(onLettre)
    // Hauteur relue à chaque toucher : elle change avec le mini-lecteur.
    fun lettreA(y: Float, hauteur: Int): String =
        lettres[((y / hauteur.coerceAtLeast(1)) * lettres.size).toInt().coerceIn(0, lettres.lastIndex)]
    fun glisser(l: String) {
        if (l != active) {
            active = l
            choisir(l)
        }
    }
    BoxWithConstraints(modifier.fillMaxHeight().semantics { contentDescription = tr(R.string.fast_scroll) }) {
        val place = ((maxHeight - 16.dp) / with(LocalDensity.current) { 15.sp.toDp() }).toInt().coerceAtLeast(1)
        val pas = (lettres.size + place - 1) / place
        Column(
            Modifier
                .fillMaxHeight()
                .widthIn(min = LARGEUR_ALPHABET)
                .padding(vertical = 8.dp)
                // Toucher deux fois la même lettre y ramène deux fois.
                .pointerInput(lettres) { detectTapGestures { choisir(lettreA(it.y, size.height)) } }
                .pointerInput(lettres) {
                    detectDragGestures(
                        onDragStart = { glisser(lettreA(it.y, size.height)) },
                        onDragEnd = { active = null },
                        onDragCancel = { active = null },
                    ) { change, _ -> glisser(lettreA(change.position.y, size.height)) }
                },
            verticalArrangement = Arrangement.SpaceEvenly,
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            lettres.filterIndexed { i, _ -> i % pas == 0 }.forEach { l ->
                Text(
                    l,
                    fontSize = 10.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = if (l == active) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}

/** Bulle affichant la lettre en cours pendant le défilement rapide. */
@Composable
fun BulleLettre(lettre: String?, modifier: Modifier = Modifier) {
    lettre ?: return
    Box(
        modifier
            .size(72.dp)
            .background(MaterialTheme.colorScheme.primary, CircleShape),
        contentAlignment = Alignment.Center,
    ) {
        Text(lettre, fontSize = 30.sp, fontWeight = FontWeight.Bold, color = MaterialTheme.colorScheme.onPrimary)
    }
}
