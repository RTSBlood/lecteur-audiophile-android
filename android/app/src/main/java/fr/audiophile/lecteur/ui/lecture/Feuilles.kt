package fr.audiophile.lecteur.ui.lecture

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
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.produceState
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
import fr.audiophile.lecteur.core.QueueItem
import fr.audiophile.lecteur.core.SignalPath
import fr.audiophile.lecteur.core.SignalQuality
import fr.audiophile.lecteur.core.TrackInfo
import fr.audiophile.lecteur.engine.CacheFile
import fr.audiophile.lecteur.engine.Moteur
import fr.audiophile.lecteur.engine.elementFile
import fr.audiophile.lecteur.ui.PleinEcranFenetre
import fr.audiophile.lecteur.ui.components.ActionMenu
import fr.audiophile.lecteur.ui.components.EtatReorganisation
import fr.audiophile.lecteur.ui.components.LocalNav
import fr.audiophile.lecteur.ui.components.MaintienGeste
import fr.audiophile.lecteur.ui.components.MenuMorceau
import fr.audiophile.lecteur.ui.components.Pochette
import fr.audiophile.lecteur.ui.components.appuiLong
import fr.audiophile.lecteur.ui.components.emplacementReorganisable
import fr.audiophile.lecteur.ui.components.formatDuree
import fr.audiophile.lecteur.ui.components.formatDureeLongue
import fr.audiophile.lecteur.ui.components.pluriel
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
        Moteur.lancer { moveInQueue(de.toUInt(), vers.toUInt()) }
    }
    var menu by remember { mutableStateOf<Pair<Int, TrackInfo>?>(null) }
    LaunchedEffect(Unit) { if (courant > 0) liste.scrollToItem(courant) }

    ModalBottomSheet(onDismissRequest = onFermer) {
        PleinEcranFenetre()
        Column(Modifier.navigationBarsPadding()) {
            Row(Modifier.padding(horizontal = 20.dp), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text("File d'attente", style = MaterialTheme.typography.titleLarge)
                    val restant = etatFile?.remainingMs ?: 0L
                    Text(
                        "${pluriel(longueur, "morceau", "morceaux")} · ${formatDureeLongue(restant)} restantes",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                TextButton(onClick = {
                    Moteur.lancer { clearQueue() }
                    onFermer()
                }) {
                    Icon(Icons.Rounded.ClearAll, null)
                    Text(" Vider")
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
                        onMenu = { t -> menu = src to t },
                    )
                }
            }
            Spacer(Modifier.height(8.dp))
        }
    }
    menu?.let { (index, t) ->
        MenuMorceau(t, onFermer = { menu = null }, nav = nav) { fermer ->
            ActionMenu(Icons.Rounded.RemoveCircleOutline, "Retirer de la file d'attente") {
                Moteur.lancer { removeFromQueue(index.toUInt()) }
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
    onMenu: (TrackInfo) -> Unit,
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
                onClickLabel = "Lire ce morceau",
                onLongClickLabel = "Options du morceau",
                onLongClick = appuiLong(haptique) { t?.let(onMenu) },
                onClick = { Moteur.lancer { jumpTo(src.toUInt()) } },
            )
            .semantics {
                // Équivalents du glisser-déposer pour TalkBack.
                customActions = buildList {
                    if (src > 0) {
                        add(CustomAccessibilityAction("Monter") {
                            Moteur.lancer { moveInQueue(src.toUInt(), (src - 1).toUInt()) }
                            true
                        })
                    }
                    if (src < longueur - 1) {
                        add(CustomAccessibilityAction("Descendre") {
                            Moteur.lancer { moveInQueue(src.toUInt(), (src + 1).toUInt()) }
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
                        .background(Color.Black.copy(alpha = 0.45f), MaterialTheme.shapes.small),
                    contentAlignment = Alignment.Center,
                ) { Icon(Icons.Rounded.GraphicEq, "En cours", tint = MaterialTheme.colorScheme.primary) }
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
                t?.let { "${it.artist.ifEmpty { "Artiste inconnu" }} · ${formatDuree(it.durationMs)}" } ?: "",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        // Le morceau en cours ne se retire pas d'un toucher (il s'arrêterait) :
        // son menu le permet.
        if (q != null && !estCourant) {
            IconButton(onClick = { Moteur.lancer { removeFromQueue(src.toUInt()) } }) {
                Icon(Icons.Rounded.Close, "Retirer de la file")
            }
        }
        Box(
            Modifier
                .size(48.dp)
                .poigneeReorganisation(reorg, emplacement),
            contentAlignment = Alignment.Center,
        ) {
            Icon(Icons.Rounded.DragHandle, "Glisser pour déplacer", tint = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

// ----------------------------------------------------------------------
// Trajet du signal
// ----------------------------------------------------------------------

fun libelleQualite(q: SignalQuality): String = when (q) {
    SignalQuality.BIT_PERFECT -> "Bit-perfect"
    SignalQuality.TRANSPARENT -> "Sans traitement"
    SignalQuality.TRAITE -> "Signal traité"
    SignalQuality.BITSTREAM -> "Bitstream vers l'amplificateur"
}

fun explicationQualite(q: SignalQuality): String = when (q) {
    SignalQuality.BIT_PERFECT ->
        "Les échantillons de la source arrivent inchangés au convertisseur : aucun traitement, aucun rééchantillonnage, sortie directe."
    SignalQuality.TRANSPARENT ->
        "L'application ne modifie pas le signal, mais le mixeur d'Android peut encore le mélanger, l'atténuer ou le rééchantillonner."
    SignalQuality.TRAITE ->
        "Un traitement modifie les échantillons (égaliseur, gain, volume, rééchantillonnage, audio spatial…)."
    SignalQuality.BITSTREAM ->
        "Le flux Dolby ou DTS est transmis compressé à l'amplificateur, qui le décode."
}

fun couleurQualite(q: SignalQuality): Color = when (q) {
    SignalQuality.BIT_PERFECT -> Color(0xFF7CE38B)
    SignalQuality.TRANSPARENT -> Color(0xFF9AD0FF)
    SignalQuality.TRAITE -> Color(0xFFFFC56E)
    SignalQuality.BITSTREAM -> Color(0xFFCE93D8)
}

private fun khz(hz: UInt): String {
    val k = hz.toDouble() / 1000.0
    return if (k == Math.rint(k)) String.format(Locale.FRANCE, "%.0f kHz", k) else String.format(Locale.FRANCE, "%.1f kHz", k)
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
    return String.format(Locale.FRANCE, "%d:%02d,%03d", m / 60_000, (m / 1000) % 60, m % 1000)
}

/** Mesures en direct de la sortie, rafraîchies deux fois par seconde. */
@Composable
private fun MesuresDirect() {
    val d by produceState<OutputDiagnostics?>(null) {
        while (true) {
            value = Moteur.lire<OutputDiagnostics?>(null) { outputDiagnostics() }
            delay(500)
        }
    }
    val m = d ?: return
    if (!m.active) return
    Etape(
        "Mesures en direct",
        buildList {
            add("Position affichée : ${positionPrecise(m.positionMs)}")
            add(
                if (m.measuredPositionMs >= 0) {
                    "Position mesurée (horodatage) : ${positionPrecise(m.measuredPositionMs)}" +
                        String.format(Locale.FRANCE, " · écart %+d ms", m.positionMs - m.measuredPositionMs)
                } else {
                    "Position mesurée : en attente d'un horodatage"
                }
            )
            add(
                if (m.latencyMs >= 0f) String.format(Locale.FRANCE, "Latence de sortie : %.0f ms", m.latencyMs)
                else "Latence de sortie : en cours de mesure"
            )
            if (m.compensationMs != 0) add(String.format(Locale.FRANCE, "Compensation de latence : %+d ms", m.compensationMs))
            add("Horloge : ${m.clockSource}")
            add(
                String.format(
                    Locale.FRANCE,
                    "Tampon du périphérique : %.0f ms · tampon logiciel : %.0f ms",
                    m.deviceBufferMs,
                    m.softwareBufferMs,
                )
            )
            add("Horodatages : ${m.timestampsValid} acceptés, ${m.timestampsRejected} refusés")
            if (m.burstFrames > 0u) add("Rafale du périphérique : ${m.burstFrames} trames")
            if (m.underruns > 0u) add("Interruptions du tampon : ${m.underruns}")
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
                Text("Trajet du signal", style = MaterialTheme.typography.titleLarge, modifier = Modifier.weight(1f))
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
                Text("Aucune lecture en cours.", Modifier.padding(20.dp))
                return@Column
            }
            Text(
                explicationQualite(p.quality),
                Modifier.padding(horizontal = 20.dp, vertical = 6.dp),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Etape("Source", listOf(p.sourceFormat, p.sourceQuality, p.sourceDetails, "Conteneur : ${p.container}"))
            Fleche()
            Etape("Décodage", listOf(p.decoderLabel, p.decoderName))
            Fleche()
            Etape(
                "Traitement",
                if (p.processing.isEmpty()) listOf("Aucun traitement : les échantillons ne sont pas modifiés") else p.processing.map { "• $it" },
            )
            Fleche()
            Etape("Rééchantillonnage", listOf(p.resampling))
            Fleche()
            Etape(
                "Sortie",
                buildList {
                    add("${p.outputApi} · ${p.outputMode}")
                    add("${p.outputFormat} · ${khz(p.outputRate)} · ${p.outputChannels}")
                    if (p.hardwareRate > 0u) add("Matériel : ${khz(p.hardwareRate)} · ${p.hardwareFormat}")
                    add(p.outputDevice)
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
        title = { Text("Minuterie de mise en veille") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                when {
                    fin != null -> Text(
                        "Arrêt prévu à ${SimpleDateFormat("HH:mm", Locale.FRANCE).format(Date(fin))}, avec un fondu progressif.",
                        color = MaterialTheme.colorScheme.primary,
                    )
                    finMorceau -> Text("Arrêt à la fin du morceau en cours.", color = MaterialTheme.colorScheme.primary)
                }
                listOf(5, 15, 30, 45, 60, 90, 120).forEach { m ->
                    TextButton(onClick = {
                        Moteur.lancer { setSleepTimer(m.toUInt(), false) }
                        onFermer()
                    }) { Text(if (m < 60) "$m minutes" else if (m == 60) "1 heure" else "${m / 60} h ${if (m % 60 > 0) "${m % 60} min" else ""}".trim()) }
                }
                TextButton(onClick = {
                    Moteur.lancer { setSleepTimer(0u, true) }
                    onFermer()
                }) { Text("À la fin du morceau") }
            }
        },
        confirmButton = {
            if (fin != null || finMorceau) {
                TextButton(onClick = {
                    Moteur.lancer { cancelSleepTimer() }
                    onFermer()
                }) { Text("Désactiver") }
            }
        },
        dismissButton = { TextButton(onClick = onFermer) { Text("Fermer") } },
    )
}
