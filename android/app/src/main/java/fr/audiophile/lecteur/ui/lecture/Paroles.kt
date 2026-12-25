package fr.audiophile.lecteur.ui.lecture

import fr.audiophile.lecteur.R
import fr.audiophile.lecteur.tr
import android.os.Build
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.collectIsDraggedAsState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Lyrics
import androidx.compose.material.icons.rounded.Sync
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.blur
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import fr.audiophile.lecteur.core.LyricCursor
import fr.audiophile.lecteur.core.LyricLine
import fr.audiophile.lecteur.core.LyricsData
import fr.audiophile.lecteur.core.TrackInfo
import fr.audiophile.lecteur.engine.Moteur
import fr.audiophile.lecteur.ui.components.Chargement
import fr.audiophile.lecteur.ui.components.EtatVide
import fr.audiophile.lecteur.ui.components.horlogeLecture

private val CURSEUR_VIDE = LyricCursor(line = -1, word = -1, wordProgress = 0f, lineProgress = 0f)

/**
 * Paroles synchronisées : défilement automatique, lignes inactives estompées
 * et floutées, surlignage progressif mot à mot (LRC enrichi), toucher une
 * ligne pour s'y rendre, défilement manuel avec bouton de resynchronisation.
 *
 * Le curseur suit la même horloge que la barre de progression : paroles et barre
 * ne peuvent pas se désynchroniser. Il n'est relu à chaque image que pendant une
 * ligne surlignée mot à mot, sinon au début de la ligne suivante.
 */
@Composable
fun VueParoles(t: TrackInfo, couleur: Color, modifier: Modifier = Modifier) {
    // Un état par morceau : « Aucune parole » seulement une fois la réponse lue.
    val donnees = remember(t.id, t.path, t.artKey) { mutableStateOf<LyricsData?>(null) }
    val lues = remember(t.id, t.path, t.artKey) { mutableStateOf(false) }
    LaunchedEffect(t.id, t.path, t.artKey) {
        donnees.value = Moteur.lire<LyricsData?>(null) { lyrics(t) }
        lues.value = true
    }
    val d = donnees.value
    if (!lues.value) {
        Chargement(modifier)
        return
    }
    if (d == null || d.lines.isEmpty()) {
        EtatVide(
            Icons.Rounded.Lyrics,
            tr(R.string.no_lyrics),
            tr(R.string.no_lyrics_text),
            modifier,
        )
        return
    }
    if (!d.synced) {
        LazyColumn(modifier.fillMaxSize().padding(horizontal = 24.dp)) {
            item { Spacer(Modifier.height(16.dp)) }
            itemsIndexed(d.lines) { _, l ->
                Text(l.text, style = MaterialTheme.typography.titleLarge, color = couleur, modifier = Modifier.padding(vertical = 4.dp))
            }
            item {
                Text(d.source, style = MaterialTheme.typography.bodySmall, color = couleur.copy(alpha = 0.5f), modifier = Modifier.padding(vertical = 24.dp))
            }
        }
        return
    }

    val debuts = remember(d) { d.lines.map { it.startMs } }
    val position = horlogeLecture(d) { p ->
        val suivante = debuts.binarySearch(p).let { if (it >= 0) it + 1 else -it - 1 }
        val active = d.lines.getOrNull(suivante - 1)
        when {
            active != null && active.words.isNotEmpty() && p < active.endMs -> null
            suivante < debuts.size -> debuts[suivante] - p
            else -> Long.MAX_VALUE
        }
    }
    val curseur = remember(d) { mutableStateOf(CURSEUR_VIDE) }
    LaunchedEffect(d) {
        snapshotFlow { position.value }.collect { p ->
            curseur.value = try {
                Moteur.core.lyricsCursor(p)
            } catch (e: Exception) {
                CURSEUR_VIDE
            }
        }
    }
    val ligneActive by remember(d) { derivedStateOf { curseur.value.line } }

    val liste = rememberLazyListState()
    var auto by remember { mutableStateOf(true) }
    val glisse by liste.interactionSource.collectIsDraggedAsState()
    LaunchedEffect(glisse) { if (glisse) auto = false }

    BoxWithConstraints(modifier.fillMaxSize()) {
        val hauteurPx = with(LocalDensity.current) { maxHeight.toPx() }
        LaunchedEffect(ligneActive, auto) {
            if (auto && ligneActive >= 0) {
                liste.animateScrollToItem(ligneActive + 1, scrollOffset = -(hauteurPx * 0.3f).toInt())
            }
        }
        LazyColumn(state = liste, modifier = Modifier.fillMaxSize()) {
            item { Spacer(Modifier.height(maxHeight * 0.3f)) }
            itemsIndexed(d.lines, contentType = { _, _ -> "ligne" }) { i, ligne ->
                LigneParole(ligne, i, ligneActive, { curseur.value }, couleur) {
                    auto = true
                    Moteur.commander { seek(ligne.startMs) }
                }
            }
            item {
                Text(
                    d.source,
                    style = MaterialTheme.typography.bodySmall,
                    color = couleur.copy(alpha = 0.5f),
                    modifier = Modifier.padding(horizontal = 24.dp, vertical = 24.dp),
                )
                Spacer(Modifier.height(maxHeight * 0.5f))
            }
        }
        if (!auto) {
            FilledTonalButton(
                onClick = { auto = true },
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    .padding(16.dp),
            ) {
                Icon(Icons.Rounded.Sync, null)
                Text("  " + tr(R.string.resync))
            }
        }
    }
}

@Composable
private fun LigneParole(
    ligne: LyricLine,
    index: Int,
    active: Int,
    curseur: () -> LyricCursor,
    couleur: Color,
    onClick: () -> Unit,
) {
    val estActive = index == active
    val passee = index < active
    val alpha by animateFloatAsState(if (estActive) 1f else if (passee) 0.45f else 0.32f, label = "alpha")
    val echelle by animateFloatAsState(if (estActive) 1f else 0.96f, label = "echelle")
    val flou = if (!estActive && Build.VERSION.SDK_INT >= 31) 1.5.dp else 0.dp
    Box(
        Modifier
            .fillMaxWidth()
            .clickable(onClickLabel = tr(R.string.go_to_passage), onClick = onClick)
            .padding(horizontal = 24.dp, vertical = 10.dp)
            .graphicsLayer {
                this.alpha = alpha
                scaleX = echelle
                scaleY = echelle
                transformOrigin = androidx.compose.ui.graphics.TransformOrigin(0f, 0.5f)
            }
            .blur(flou),
    ) {
        if (estActive && ligne.words.isNotEmpty()) {
            MotsActifs(ligne, curseur, couleur)
        } else {
            Text(
                ligne.text.ifEmpty { "♪" },
                color = couleur,
                fontSize = 26.sp,
                lineHeight = 32.sp,
                fontWeight = FontWeight.Bold,
            )
        }
    }
}

/** Surlignage progressif mot à mot de la ligne active (lu à chaque image). */
@Composable
private fun MotsActifs(ligne: LyricLine, curseur: () -> LyricCursor, couleur: Color) {
    val c = curseur()
    val eteinte = couleur.copy(alpha = 0.35f)
    val texte = buildAnnotatedString {
        ligne.words.forEachIndexed { k, w ->
            val col = when {
                k < c.word -> couleur
                k == c.word -> lerp(eteinte, couleur, c.wordProgress)
                else -> eteinte
            }
            withStyle(SpanStyle(color = col)) { append(w.text) }
        }
    }
    Text(
        texte,
        color = couleur,
        fontSize = 26.sp,
        lineHeight = 32.sp,
        fontWeight = FontWeight.Bold,
    )
}
