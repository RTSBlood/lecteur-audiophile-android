package fr.audiophile.lecteur.ui.lecture

import fr.audiophile.lecteur.R
import fr.audiophile.lecteur.tr
import fr.audiophile.lecteur.trn
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ArrowDownward
import androidx.compose.material.icons.rounded.Bedtime
import androidx.compose.material.icons.rounded.ClearAll
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.DragHandle
import androidx.compose.material.icons.rounded.GraphicEq
import androidx.compose.material.icons.rounded.RemoveCircleOutline
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.coerceAtMost
import androidx.compose.ui.unit.dp
import fr.audiophile.lecteur.core.OutputDiagnostics
import fr.audiophile.lecteur.core.OutputKind
import fr.audiophile.lecteur.core.QueueItem
import fr.audiophile.lecteur.core.SignalPath
import fr.audiophile.lecteur.core.SignalQuality
import fr.audiophile.lecteur.engine.CacheFile
import fr.audiophile.lecteur.engine.Moteur
import fr.audiophile.lecteur.engine.elementFile
import fr.audiophile.lecteur.ui.PleinEcranFenetre
import fr.audiophile.lecteur.ui.components.ActionMenu
import fr.audiophile.lecteur.ui.components.EffetVisible
import fr.audiophile.lecteur.ui.components.EtatReorganisation
import fr.audiophile.lecteur.ui.components.LocalNav
import fr.audiophile.lecteur.ui.components.MaintienGeste
import fr.audiophile.lecteur.ui.components.MenuMorceau
import fr.audiophile.lecteur.ui.components.Pochette
import fr.audiophile.lecteur.ui.components.appuiLong
import fr.audiophile.lecteur.ui.components.emplacementReorganisable
import fr.audiophile.lecteur.ui.components.formatDuree
import fr.audiophile.lecteur.ui.components.formatDureeLongue
import fr.audiophile.lecteur.ui.components.poigneeReorganisation
import fr.audiophile.lecteur.ui.components.rememberEtatReorganisation
import kotlinx.coroutines.delay
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

// ----------------------------------------------------------------------
// File d'attente
// ----------------------------------------------------------------------

/**
 * File d'attente : seules les lignes visibles sont lues dans le moteur (par
 * pages), la file peut donc compter des milliers de morceaux.
 *
 * Chaque ligne a une poignée : la glisser déplace le morceau (la liste défile
 * d'elle-même près des bords) ; le déplacement n'est envoyé à Rust qu'au
 * dépôt. Un appui long ouvre le menu du morceau.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun FeuilleFile(onFermer: () -> Unit) {
    val nav = LocalNav.current
    val etatFile by Moteur.file.collectAsState()
    val etat by Moteur.etat.collectAsState()
    val courant = etat?.queueIndex?.toInt() ?: -1
    val longueur = etatFile?.length?.toInt() ?: 0
    val version = etatFile?.version
    val liste = rememberLazyListState()
    val reorg = rememberEtatReorganisation(liste, longueur, version) { de, vers ->
        CacheFile.enMemoire(de)?.let { q -> Moteur.commander { moveInQueue(q.uid, vers.toUInt()) } }
    }
    var menu by remember { mutableStateOf<QueueItem?>(null) }
    // Assez souvent pour une durée affichée en minutes.
    var position by remember { mutableLongStateOf(Moteur.positionMs()) }
    EffetVisible(etat?.currentUid) {
        while (true) {
            position = Moteur.positionMs()
            delay(5_000)
        }
    }
    LaunchedEffect(Unit) { if (courant > 0) liste.scrollToItem(courant) }

    ModalBottomSheet(onDismissRequest = onFermer) {
        PleinEcranFenetre()
        Column(Modifier.navigationBarsPadding()) {
            Row(Modifier.padding(horizontal = 20.dp), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(tr(R.string.queue), style = MaterialTheme.typography.titleLarge)
                    val restant = ((etat?.queueRemainingMs ?: 0L) - position).coerceAtLeast(0L)
                    Text(
                        tr(R.string.queue_summary, trn(R.plurals.n_tracks, longueur), formatDureeLongue(restant)),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                TextButton(onClick = {
                    Moteur.commander { clearQueue() }
                    onFermer()
                }) {
                    Icon(Icons.Rounded.ClearAll, null)
                    Text(" " + tr(R.string.clear_queue))
                }
            }
            HorizontalDivider(Modifier.padding(vertical = 8.dp))
            // Hauteur limitée à 60 % de l'écran : la feuille reste entière en paysage.
            val hauteurListe = (LocalConfiguration.current.screenHeightDp * 0.6f).dp.coerceAtMost(480.dp)
            LazyColumn(state = liste, modifier = Modifier.height(hauteurListe)) {
                items(count = longueur, contentType = { "file" }) { i ->
                    MaintienGeste(reorg, i)
                    val src = reorg.source(i)
                    val charge by elementFile(src, version)
                    // Lecture immédiate dans le cache : pendant un déplacement,
                    // la ligne montre tout de suite le bon morceau.
                    val q = CacheFile.enMemoire(src) ?: charge
                    LigneFile(
                        emplacement = i,
                        src = src,
                        q = q,
                        estCourant = src == courant,
                        longueur = longueur,
                        reorg = reorg,
                        onMenu = { menu = it },
                    )
                }
            }
            Spacer(Modifier.height(8.dp))
        }
    }
    menu?.let { q ->
        MenuMorceau(q.track, onFermer = { menu = null }, nav = nav) { fermer ->
            ActionMenu(Icons.Rounded.RemoveCircleOutline, tr(R.string.remove_from_queue)) {
                Moteur.commander { removeFromQueue(q.uid) }
                fermer()
            }
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun LigneFile(
    emplacement: Int,
    src: Int,
    q: QueueItem?,
    estCourant: Boolean,
    longueur: Int,
    reorg: EtatReorganisation,
    onMenu: (QueueItem) -> Unit,
) {
    val haptique = LocalHapticFeedback.current
    val saisi = reorg.estSaisi(emplacement)
    val t = q?.track
    val fond = when {
        saisi -> MaterialTheme.colorScheme.surfaceContainerHighest
        estCourant -> MaterialTheme.colorScheme.primary.copy(alpha = 0.12f)
        else -> Color.Transparent
    }
    Row(
        Modifier
            .emplacementReorganisable(reorg, emplacement)
            .shadow(if (saisi) 8.dp else 0.dp)
            .background(fond)
            .fillMaxWidth()
            .heightIn(min = 60.dp)
            .combinedClickable(
                enabled = q != null && !reorg.actif,
                onClickLabel = tr(R.string.play_this_track),
                onLongClickLabel = tr(R.string.track_options),
                onLongClick = appuiLong(haptique) { q?.let(onMenu) },
                onClick = { q?.let { Moteur.commander { jumpTo(it.uid, false) } } },
            )
            .semantics {
                // Équivalents du glisser-déposer pour TalkBack.
                val uid = q?.uid
                customActions = buildList {
                    if (uid != null && src > 0) {
                        add(CustomAccessibilityAction(tr(R.string.move_up)) {
                            Moteur.commander { moveInQueue(uid, (src - 1).toUInt()) }
                            true
                        })
                    }
                    if (uid != null && src < longueur - 1) {
                        add(CustomAccessibilityAction(tr(R.string.move_down)) {
                            Moteur.commander { moveInQueue(uid, (src + 1).toUInt()) }
                            true
                        })
                    }
                }
            }
            .padding(start = 16.dp, top = 4.dp, bottom = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box {
            Pochette(t?.artKey, Modifier.size(44.dp))
            if (estCourant) {
                Box(
                    Modifier
                        .size(44.dp)
                        .background(Color.Black.copy(alpha = 0.65f), MaterialTheme.shapes.small),
                    contentAlignment = Alignment.Center,
                ) { Icon(Icons.Rounded.GraphicEq, tr(R.string.now_playing_short), tint = MaterialTheme.colorScheme.primary) }
            }
        }
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Text(
                t?.title ?: "…",
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                fontWeight = if (estCourant) FontWeight.SemiBold else FontWeight.Normal,
                color = if (estCourant) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface,
            )
            Text(
                t?.let { "${it.artist.ifEmpty { tr(R.string.unknown_artist) }} · ${formatDuree(it.durationMs)}" } ?: "",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        // Le morceau en cours ne se retire pas d'un toucher (il s'arrêterait) :
        // son menu le permet.
        if (q != null && !estCourant) {
            IconButton(onClick = { Moteur.commander { removeFromQueue(q.uid) } }) {
                Icon(Icons.Rounded.Close, tr(R.string.remove_from_queue_short))
            }
        }
        Box(
            Modifier
                .size(48.dp)
                .poigneeReorganisation(reorg, emplacement),
            contentAlignment = Alignment.Center,
        ) {
            Icon(Icons.Rounded.DragHandle, tr(R.string.drag_to_move), tint = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

// ----------------------------------------------------------------------
// Trajet du signal
// ----------------------------------------------------------------------

fun libelleQualite(q: SignalQuality): String = when (q) {
    SignalQuality.BIT_PERFECT -> "Bit-perfect"
    SignalQuality.TRANSPARENT -> tr(R.string.q_transparent)
    SignalQuality.TRAITE -> tr(R.string.q_processed)
    SignalQuality.BITSTREAM -> tr(R.string.q_bitstream)
}

fun explicationQualite(q: SignalQuality): String = when (q) {
    SignalQuality.BIT_PERFECT ->
        tr(R.string.q_bitperfect_desc)
    SignalQuality.TRANSPARENT ->
        tr(R.string.q_transparent_desc)
    SignalQuality.TRAITE ->
        tr(R.string.q_processed_desc)
    SignalQuality.BITSTREAM ->
        tr(R.string.q_bitstream_desc)
}

fun couleurQualite(q: SignalQuality): Color = when (q) {
    SignalQuality.BIT_PERFECT -> Color(0xFF7CE38B)
    SignalQuality.TRANSPARENT -> Color(0xFF9AD0FF)
    SignalQuality.TRAITE -> Color(0xFFFFC56E)
    SignalQuality.BITSTREAM -> Color(0xFFCE93D8)
}

private fun khz(hz: UInt): String {
    val k = hz.toDouble() / 1000.0
    return if (k == Math.rint(k)) String.format(Locale.getDefault(), "%.0f kHz", k) else String.format(Locale.getDefault(), "%.1f kHz", k)
}

@Composable
private fun Etape(titre: String, lignes: List<String>) {
    Column(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = 20.dp, vertical = 6.dp)
            .background(MaterialTheme.colorScheme.surfaceContainerHigh, RoundedCornerShape(14.dp))
            .padding(14.dp),
    ) {
        Text(titre, style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.primary)
        Spacer(Modifier.height(2.dp))
        lignes.filter { it.isNotBlank() }.forEach { Text(it, style = MaterialTheme.typography.bodyMedium) }
    }
}

/** Flèche décorative entre deux étapes du trajet (lu de haut en bas). */
@Composable
private fun Fleche() {
    Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
        Icon(
            Icons.Rounded.ArrowDownward,
            contentDescription = null,
            modifier = Modifier.size(18.dp),
            tint = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

/** Position en minutes, secondes et millièmes (« 1:23,456 »). */
private fun positionPrecise(ms: Long): String {
    val m = ms.coerceAtLeast(0)
    return String.format(Locale.getDefault(), "%d:%02d,%03d", m / 60_000, (m / 1000) % 60, m % 1000)
}

/** Mesures en direct de la sortie, rafraîchies deux fois par seconde. */
@Composable
private fun MesuresDirect() {
    var d by remember { mutableStateOf<OutputDiagnostics?>(null) }
    EffetVisible {
        while (true) {
            d = Moteur.lire<OutputDiagnostics?>(null) { outputDiagnostics() }
            delay(500)
        }
    }
    val m = d ?: return
    if (!m.active) return
    Etape(
        tr(R.string.live_measurements),
        buildList {
            add(tr(R.string.m_position_shown, positionPrecise(m.positionMs)))
            add(
                if (m.measuredPositionMs >= 0) {
                    tr(R.string.m_position_measured, positionPrecise(m.measuredPositionMs), String.format(Locale.getDefault(), "%+d", m.positionMs - m.measuredPositionMs))
                } else {
                    tr(R.string.m_position_waiting)
                }
            )
            add(
                if (m.latencyMs >= 0f) tr(R.string.m_latency, String.format(Locale.getDefault(), "%.0f", m.latencyMs))
                else tr(R.string.m_latency_measuring)
            )
            if (m.compensationMs != 0) add(tr(R.string.m_compensation, String.format(Locale.getDefault(), "%+d", m.compensationMs)))
            add(tr(R.string.m_clock, m.clockSource))
            add(
                String.format(
                    Locale.getDefault(),
                    tr(R.string.m_buffers),
                    m.deviceBufferMs,
                    m.softwareBufferMs,
                )
            )
            add(tr(R.string.m_timestamps, m.timestampsValid, m.timestampsRejected))
            if (m.burstFrames > 0u) add(tr(R.string.m_burst, m.burstFrames))
            if (m.underruns > 0u) add(tr(R.string.m_underruns, m.underruns))
        },
    )
}

/** Inspecteur du trajet du signal audio : source → décodage → traitements → sortie. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun FeuilleSignal(onFermer: () -> Unit) {
    val s: SignalPath? by Moteur.signal.collectAsState()
    ModalBottomSheet(onDismissRequest = onFermer) {
        PleinEcranFenetre()
        val p = s
        Column(
            Modifier
                .navigationBarsPadding()
                .verticalScroll(rememberScrollState())
                .padding(bottom = 16.dp),
        ) {
            Row(Modifier.padding(horizontal = 20.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(tr(R.string.signal_path), style = MaterialTheme.typography.titleLarge, modifier = Modifier.weight(1f))
                if (p != null) {
                    val c = couleurQualite(p.quality)
                    Text(
                        libelleQualite(p.quality),
                        color = c,
                        style = MaterialTheme.typography.labelLarge,
                        modifier = Modifier
                            .background(c.copy(alpha = 0.15f), RoundedCornerShape(50))
                            .padding(horizontal = 10.dp, vertical = 4.dp),
                    )
                }
            }
            if (p == null) {
                Text(tr(R.string.nothing_playing), Modifier.padding(20.dp))
                return@Column
            }
            Text(
                explicationQualite(p.quality),
                Modifier.padding(horizontal = 20.dp, vertical = 6.dp),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Etape(tr(R.string.step_source), listOf(p.sourceFormat, p.sourceQuality, p.sourceDetails, tr(R.string.container_is, p.container)))
            Fleche()
            Etape(tr(R.string.step_decoding), listOf(p.decoderLabel, p.decoderName))
            Fleche()
            Etape(
                tr(R.string.step_processing),
                if (p.processing.isEmpty()) listOf(tr(R.string.no_processing)) else p.processing.map { "• $it" },
            )
            Fleche()
            Etape(tr(R.string.step_resampling), listOf(p.resampling))
            Fleche()
            // En Bluetooth, le « matériel » vu par Android est le flux remis au
            // codec (LDAC, aptX…), qui le convertit encore à sa propre
            // fréquence : l'inspecteur le dit au lieu de laisser croire que
            // c'est la fréquence des écouteurs.
            val bluetooth = p.outputKind == OutputKind.BLUETOOTH
            Etape(
                tr(R.string.step_output),
                buildList {
                    add("${p.outputApi} · ${p.outputMode}")
                    add("${p.outputFormat} · ${khz(p.outputRate)} · ${p.outputChannels}")
                    if (p.hardwareRate > 0u) {
                        val materiel = listOf(khz(p.hardwareRate), p.hardwareFormat, p.hardwareChannels)
                            .filter { it.isNotEmpty() }
                            .joinToString(" · ")
                        add(tr(if (bluetooth) R.string.hardware_bluetooth_is else R.string.hardware_is, materiel))
                    }
                    add(p.outputDevice)
                    if (bluetooth) add(tr(R.string.bluetooth_codec_note))
                },
            )
            MesuresDirect()
        }
    }
}

// ----------------------------------------------------------------------
// Minuterie de mise en veille
// ----------------------------------------------------------------------

@Composable
fun DialogueMinuterie(onFermer: () -> Unit) {
    val etat by Moteur.etat.collectAsState()
    val fin = etat?.sleepTimerEndMs
    val finMorceau = etat?.sleepEndOfTrack == true
    AlertDialog(
        onDismissRequest = onFermer,
        icon = { Icon(Icons.Rounded.Bedtime, null) },
        title = { Text(tr(R.string.sleep_timer)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                when {
                    fin != null -> Text(
                        tr(R.string.sleep_at, SimpleDateFormat("HH:mm", Locale.getDefault()).format(Date(fin))),
                        color = MaterialTheme.colorScheme.primary,
                    )
                    finMorceau -> Text(tr(R.string.sleep_end_of_track), color = MaterialTheme.colorScheme.primary)
                }
                listOf(5, 15, 30, 45, 60, 90, 120).forEach { m ->
                    TextButton(onClick = {
                        Moteur.commander { setSleepTimer(m.toUInt(), false) }
                        onFermer()
                    }) { Text(if (m < 60) trn(R.plurals.n_minutes, m) else if (m == 60) tr(R.string.one_hour) else "${m / 60} h ${if (m % 60 > 0) "${m % 60} min" else ""}".trim()) }
                }
                TextButton(onClick = {
                    Moteur.commander { setSleepTimer(0u, true) }
                    onFermer()
                }) { Text(tr(R.string.end_of_track)) }
            }
        },
        confirmButton = {
            if (fin != null || finMorceau) {
                TextButton(onClick = {
                    Moteur.commander { cancelSleepTimer() }
                    onFermer()
                }) { Text(tr(R.string.turn_off)) }
            }
        },
        dismissButton = { TextButton(onClick = onFermer) { Text(tr(R.string.close)) } },
    )
}
