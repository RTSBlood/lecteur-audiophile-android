package fr.audiophile.lecteur.ui.lecture

import fr.audiophile.lecteur.R
import fr.audiophile.lecteur.tr
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.SkipNext
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.withFrameMillis
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import fr.audiophile.lecteur.core.PlaybackStatus
import fr.audiophile.lecteur.engine.Moteur
import fr.audiophile.lecteur.ui.components.Pochette
import fr.audiophile.lecteur.ui.components.paysageCompact
import kotlinx.coroutines.delay
import kotlin.math.abs
import kotlin.math.roundToInt

/**
 * Position de lecture, lue dans l'horloge unique de Rust à chaque image
 * pendant la lecture (appel très peu coûteux), toutes les 250 ms sinon. La
 * barre de progression, le mini-lecteur et les paroles partagent cette valeur.
 * Les composants qui la lisent via `.value` dans leur propre portée sont les
 * seuls recomposés à chaque image.
 */
@Composable
fun positionLecture(): State<Long> {
    val etat by Moteur.etat.collectAsState()
    val pos = remember { mutableLongStateOf(Moteur.positionMs()) }
    val joue = etat?.status == PlaybackStatus.LECTURE
    LaunchedEffect(joue, etat?.currentUid, etat?.positionMs) {
        while (true) {
            pos.longValue = Moteur.positionMs()
            if (joue) withFrameMillis { } else delay(250)
        }
    }
    return pos
}

@Composable
fun MiniLecteur(onOuvrir: () -> Unit) {
    val etat by Moteur.etat.collectAsState()
    val t = etat?.current ?: return
    val position = positionLecture()
    val duree = (etat?.durationMs ?: 0L).coerceAtLeast(1L)
    val joue = etat?.status == PlaybackStatus.LECTURE || etat?.status == PlaybackStatus.CHARGEMENT

    // Balayer horizontalement pour changer de morceau.
    val decalage = remember { mutableFloatStateOf(0f) }
    val seuil = with(LocalDensity.current) { 72.dp.toPx() }
    val anime by animateFloatAsState(decalage.floatValue, label = "balayage")
    // Paysage : mini-lecteur plus bas, la hauteur va au contenu.
    val compact = paysageCompact()

    Column(Modifier.fillMaxWidth()) {
        LinearProgressIndicator(
            progress = { (position.value.toFloat() / duree).coerceIn(0f, 1f) },
            modifier = Modifier
                .fillMaxWidth()
                .height(2.dp),
            trackColor = Color.Transparent,
        )
        Row(
            Modifier
                .fillMaxWidth()
                .clickable(onClickLabel = tr(R.string.open_player), onClick = onOuvrir)
                .pointerInput(Unit) {
                    detectHorizontalDragGestures(
                        onDragEnd = {
                            val d = decalage.floatValue
                            if (abs(d) > seuil) Moteur.commander { if (d < 0) next() else previous() }
                            decalage.floatValue = 0f
                        },
                        onDragCancel = { decalage.floatValue = 0f },
                    ) { change, dx ->
                        change.consume()
                        decalage.floatValue += dx
                    }
                }
                .semantics {
                    customActions = listOf(
                        CustomAccessibilityAction(tr(R.string.next_track)) { Moteur.commander { next() }; true },
                        CustomAccessibilityAction(tr(R.string.prev_track)) { Moteur.commander { previous() }; true },
                    )
                }
                .padding(horizontal = 12.dp, vertical = if (compact) 4.dp else 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(
                Modifier
                    .weight(1f)
                    .offset { IntOffset(anime.roundToInt(), 0) }
                    .graphicsLayer { alpha = 1f - (abs(anime) / (seuil * 3)).coerceIn(0f, 0.6f) },
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Pochette(t.artKey, Modifier.size(if (compact) 40.dp else 46.dp))
                Spacer(Modifier.width(12.dp))
                Column(Modifier.weight(1f)) {
                    Text(t.title, style = MaterialTheme.typography.titleSmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(
                        t.artist.ifEmpty { tr(R.string.unknown_artist) },
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            IconButton(onClick = { Moteur.commander { toggle() } }) {
                Icon(if (joue) Icons.Rounded.Pause else Icons.Rounded.PlayArrow, if (joue) tr(R.string.pause) else tr(R.string.play))
            }
            IconButton(onClick = { Moteur.commander { next() } }) {
                Icon(Icons.Rounded.SkipNext, tr(R.string.next_track))
            }
        }
    }
}
