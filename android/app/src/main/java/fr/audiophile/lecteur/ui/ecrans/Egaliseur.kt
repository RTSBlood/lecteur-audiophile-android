package fr.audiophile.lecteur.ui.ecrans

import fr.audiophile.lecteur.R
import fr.audiophile.lecteur.tr
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import fr.audiophile.lecteur.core.AudioSettings
import fr.audiophile.lecteur.core.EqBand
import fr.audiophile.lecteur.engine.Moteur
import fr.audiophile.lecteur.ui.components.MargeEcran
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import java.util.Locale
import kotlin.math.log10
import kotlin.math.pow

private const val PERSONNALISE = "Personnalisé"

/** Nom affiché d'un préréglage : l'identifiant (enregistré dans les réglages) reste fixe. */
fun nomPrereglage(id: String): String = when (id) {
    "Plat" -> tr(R.string.eq_flat)
    "Basses renforcées" -> tr(R.string.eq_bass_boost)
    "Aigus renforcés" -> tr(R.string.eq_treble_boost)
    "Voix" -> tr(R.string.eq_vocal)
    "Classique" -> tr(R.string.eq_classical)
    "Électro" -> tr(R.string.eq_electro)
    "Acoustique" -> tr(R.string.eq_acoustic)
    "Écoute nocturne" -> tr(R.string.eq_night)
    PERSONNALISE -> tr(R.string.eq_custom)
    else -> id
}

/** Intervalle minimal entre deux applications en direct pendant un glissement. */
private const val INTERVALLE_DIRECT_MS = 40L

private fun libelleFrequence(f: Float): String =
    if (f >= 1000f) String.format(Locale.getDefault(), if (f % 1000f == 0f) "%.0f kHz" else "%.1f kHz", f / 1000f)
    else String.format(Locale.getDefault(), "%.0f Hz", f)

/** Fréquences (échelle logarithmique 20 Hz – 20 kHz) de la courbe affichée. */
private val FREQUENCES = (0 until 96).map { i -> (20.0 * 1000.0.pow(i / 95.0)).toFloat() }

/**
 * Égaliseur paramétrique. Les réglages sont appliqués en direct pendant le
 * glissement (au plus toutes les 40 ms, sans écriture en base) et enregistrés
 * une seule fois au relâchement du curseur. Le moteur applique la chaîne
 * après son tampon : le changement s'entend en quelques dizaines de ms.
 */
@Composable
fun EcranEgaliseur() {
    var s by remember { mutableStateOf<AudioSettings?>(null) }
    var prereglages by remember { mutableStateOf<List<String>>(emptyList()) }
    var courbe by remember { mutableStateOf<List<Float>>(emptyList()) }
    // Dernier réglage à appliquer en direct ; seul le plus récent compte.
    val direct = remember { Channel<AudioSettings>(Channel.CONFLATED) }

    LaunchedEffect(Unit) {
        s = Moteur.lire<AudioSettings?>(null) { audioSettings() }
        prereglages = Moteur.lire(emptyList()) { eqPresets() }
    }
    LaunchedEffect(Unit) {
        for (n in direct) {
            Moteur.lire(Unit) { previewAudioSettings(n) }
            delay(INTERVALLE_DIRECT_MS)
        }
    }
    val r = s
    LaunchedEffect(r?.eqBands, r?.eqPreampDb) {
        if (r != null) courbe = Moteur.lire(emptyList()) { eqResponse(r.eqBands, r.eqPreampDb, FREQUENCES) }
    }

    /** `enregistrer` : fin du geste, réglage persistant ; sinon aperçu en direct. */
    fun maj(n: AudioSettings, enregistrer: Boolean = true) {
        s = n
        if (enregistrer) Moteur.modifier { setAudioSettings(n) } else direct.trySend(n)
    }

    Column(Modifier.fillMaxSize()) {
        BarreRetour(tr(R.string.equalizer))
        if (r == null) return@Column
        LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 32.dp)) {
            item {
                LigneInterrupteur(
                    tr(R.string.eq_enable),
                    tr(R.string.eq_enable_desc),
                    r.eqEnabled,
                ) { v -> maj(r.copy(eqEnabled = v)) }
            }
            item {
                val primaire = MaterialTheme.colorScheme.primary
                val grille = MaterialTheme.colorScheme.outlineVariant
                Canvas(
                    Modifier
                        .fillMaxWidth()
                        .height(170.dp)
                        .padding(horizontal = MargeEcran, vertical = 8.dp)
                        .semantics { contentDescription = tr(R.string.eq_curve) },
                ) {
                    val h = size.height
                    val w = size.width
                    val y = { db: Float -> h / 2f - (db.coerceIn(-15f, 15f) / 15f) * (h / 2f) }
                    for (db in listOf(-12f, -6f, 0f, 6f, 12f)) {
                        drawLine(grille, Offset(0f, y(db)), Offset(w, y(db)), strokeWidth = if (db == 0f) 2f else 1f)
                    }
                    val lmin = log10(20f)
                    val lmax = log10(20000f)
                    for (f in listOf(100f, 1000f, 10000f)) {
                        val x = (log10(f) - lmin) / (lmax - lmin) * w
                        drawLine(grille, Offset(x, 0f), Offset(x, h), strokeWidth = 1f)
                    }
                    if (courbe.size == FREQUENCES.size) {
                        val p = Path()
                        FREQUENCES.forEachIndexed { i, f ->
                            val x = (log10(f) - lmin) / (lmax - lmin) * w
                            if (i == 0) p.moveTo(x, y(courbe[i])) else p.lineTo(x, y(courbe[i]))
                        }
                        drawPath(p, if (r.eqEnabled) primaire else grille, style = Stroke(width = 4f))
                    }
                }
            }
            item {
                LazyRow(contentPadding = PaddingValues(horizontal = MargeEcran)) {
                    items(prereglages) { nom ->
                        FilterChip(
                            selected = r.eqPreset == nom,
                            onClick = {
                                Moteur.modifier {
                                    val bandes = eqPresetBands(nom) ?: return@modifier
                                    val n = r.copy(eqPreset = nom, eqBands = bandes, eqEnabled = true)
                                    s = n
                                    setAudioSettings(n)
                                }
                            },
                            label = { Text(nomPrereglage(nom)) },
                            modifier = Modifier.padding(end = 8.dp),
                        )
                    }
                    if (r.eqPreset == PERSONNALISE) {
                        item { FilterChip(selected = true, onClick = {}, label = { Text(nomPrereglage(PERSONNALISE)) }) }
                    }
                }
            }
            item {
                Bande(tr(R.string.preamp), r.eqPreampDb) { v, fin ->
                    maj(r.copy(eqPreampDb = v), fin)
                }
            }
            items(r.eqBands.indices.toList()) { i ->
                val b = r.eqBands[i]
                Bande(libelleFrequence(b.frequency), b.gainDb) { v, fin ->
                    val bandes = r.eqBands.toMutableList()
                    bandes[i] = EqBand(b.frequency, v, b.q, b.kind)
                    // L'aperçu en direct active l'égaliseur : on entend le réglage.
                    maj(r.copy(eqBands = bandes, eqPreset = PERSONNALISE, eqEnabled = true), fin)
                }
            }
            item {
                Row(Modifier.padding(horizontal = MargeEcran), verticalAlignment = Alignment.CenterVertically) {
                    TextButton(onClick = {
                        Moteur.modifier {
                            val bandes = eqPresetBands("Plat") ?: return@modifier
                            val n = r.copy(eqPreset = "Plat", eqBands = bandes, eqPreampDb = 0f)
                            s = n
                            setAudioSettings(n)
                        }
                    }) { Text(tr(R.string.reset)) }
                    Spacer(Modifier.width(8.dp))
                    Text(
                        tr(R.string.eq_tip),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        }
    }
}

@Composable
private fun Bande(titre: String, valeur: Float, onChange: (Float, Boolean) -> Unit) {
    var v by remember(valeur) { mutableStateOf(valeur) }
    Column(Modifier.padding(horizontal = MargeEcran, vertical = 2.dp)) {
        Row {
            Text(titre, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
            Text(String.format(Locale.getDefault(), "%+.1f dB", v), color = MaterialTheme.colorScheme.primary)
        }
        Slider(
            value = v,
            onValueChange = {
                v = it
                onChange(it, false)
            },
            onValueChangeFinished = { onChange(v, true) },
            valueRange = -12f..12f,
            steps = 47,
            modifier = Modifier.semantics {
                contentDescription = tr(R.string.band_gain, titre)
                stateDescription = String.format(Locale.getDefault(), "%+.1f dB", v)
            },
        )
    }
}
