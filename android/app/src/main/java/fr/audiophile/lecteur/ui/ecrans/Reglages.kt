package fr.audiophile.lecteur.ui.ecrans

import fr.audiophile.lecteur.R
import fr.audiophile.lecteur.tr
import fr.audiophile.lecteur.trn
import android.net.Uri
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowRight
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.CreateNewFolder
import androidx.compose.material.icons.rounded.Folder
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Slider
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import fr.audiophile.lecteur.BuildConfig
import fr.audiophile.lecteur.core.AudioSettings
import fr.audiophile.lecteur.core.BurnInProtection
import fr.audiophile.lecteur.core.CrossfeedLevel
import fr.audiophile.lecteur.core.DeviceCaps
import fr.audiophile.lecteur.core.DsdMode
import fr.audiophile.lecteur.core.ReplayGainMode
import fr.audiophile.lecteur.core.TapAction
import fr.audiophile.lecteur.engine.Capacites
import fr.audiophile.lecteur.engine.EtatAnalyse
import fr.audiophile.lecteur.engine.Moteur
import fr.audiophile.lecteur.engine.dossiersIndisponibles
import fr.audiophile.lecteur.ui.accesCompletAccorde
import fr.audiophile.lecteur.ui.cheminDepuisArbre
import fr.audiophile.lecteur.ui.components.CachePochettes
import fr.audiophile.lecteur.ui.components.DialogueConfirmation
import fr.audiophile.lecteur.ui.components.LocalNav
import fr.audiophile.lecteur.ui.lecture.frequencesAnnoncees
import fr.audiophile.lecteur.ui.lecture.frequencesEcran
import fr.audiophile.lecteur.ui.lecture.modePourCadence
import fr.audiophile.lecteur.ui.components.MargeEcran
import fr.audiophile.lecteur.ui.components.Routes
import fr.audiophile.lecteur.ui.components.TitreSection
import fr.audiophile.lecteur.ui.components.formatOctets
import fr.audiophile.lecteur.ui.SectionArrierePlan
import fr.audiophile.lecteur.ui.intentionAccesComplet
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.util.Locale
import kotlin.math.roundToInt

@Composable
fun LigneInterrupteur(titre: String, sousTitre: String?, coche: Boolean, actif: Boolean = true, onChange: (Boolean) -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            // Ligne entière : TalkBack lit le titre avec l'état de l'interrupteur.
            .toggleable(value = coche, enabled = actif, role = Role.Switch, onValueChange = onChange)
            .padding(horizontal = MargeEcran, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(titre, style = MaterialTheme.typography.bodyLarge, color = if (actif) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.onSurfaceVariant)
            sousTitre?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant) }
        }
        Spacer(Modifier.width(12.dp))
        Switch(checked = coche, onCheckedChange = null, enabled = actif)
    }
}

@Composable
fun LigneLien(titre: String, valeur: String?, onClick: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
            .padding(horizontal = MargeEcran, vertical = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(titre, style = MaterialTheme.typography.bodyLarge)
            valeur?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.primary) }
        }
        Icon(Icons.AutoMirrored.Rounded.KeyboardArrowRight, null)
    }
}

@Composable
fun <T> LigneChoix(titre: String, options: List<Pair<T, String>>, actuel: T, onChoix: (T) -> Unit) {
    var ouvert by remember { mutableStateOf(false) }
    LigneLien(titre, options.firstOrNull { it.first == actuel }?.second) { ouvert = true }
    if (ouvert) {
        AlertDialog(
            onDismissRequest = { ouvert = false },
            title = { Text(titre) },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    options.forEach { (v, libelle) ->
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .selectable(selected = v == actuel, role = Role.RadioButton) {
                                    onChoix(v)
                                    ouvert = false
                                }
                                .padding(vertical = 8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            RadioButton(selected = v == actuel, onClick = null)
                            Spacer(Modifier.width(12.dp))
                            Text(libelle)
                        }
                    }
                }
            },
            confirmButton = { TextButton(onClick = { ouvert = false }) { Text(tr(R.string.close)) } },
        )
    }
}

@Composable
fun LigneCurseur(
    titre: String,
    valeur: Float,
    plage: ClosedFloatingPointRange<Float>,
    pas: Int,
    format: (Float) -> String,
    onFin: (Float) -> Unit,
) {
    var v by remember(valeur) { mutableStateOf(valeur) }
    Column(Modifier.padding(horizontal = MargeEcran, vertical = 6.dp)) {
        Row {
            Text(titre, Modifier.weight(1f), style = MaterialTheme.typography.bodyLarge)
            Text(format(v), color = MaterialTheme.colorScheme.primary)
        }
        Slider(
            value = v,
            onValueChange = { v = it },
            valueRange = plage,
            steps = pas,
            onValueChangeFinished = { onFin(v) },
            modifier = Modifier.semantics {
                contentDescription = titre
                stateDescription = format(v)
            },
        )
    }
}

/** Chemin du dossier choisi ; un message si Android n'en donne pas d'utilisable. */
private fun dossierOuErreur(uri: Uri): String? =
    cheminDepuisArbre(uri) ?: run {
        Moteur.signalerErreur(tr(R.string.folder_unusable))
        null
    }

private fun db(v: Float) = String.format(Locale.getDefault(), "%+.1f dB", v)

@Composable
fun EcranReglages() {
    val nav = LocalNav.current
    val ctx = LocalContext.current
    var s by remember { mutableStateOf<AudioSettings?>(null) }
    var dossiers by remember { mutableStateOf<List<String>>(emptyList()) }
    var dossierParoles by remember { mutableStateOf<String?>(null) }
    var cache by remember { mutableStateOf(0L) }
    var aRetirer by remember { mutableStateOf<String?>(null) }
    var verifier by remember { mutableStateOf(true) }
    val analyse by Moteur.analyse.collectAsState()
    val affichage by Moteur.affichage.collectAsState()
    val caps by produceState<DeviceCaps?>(null) { value = withContext(Dispatchers.IO) { Capacites.interroger(ctx) } }

    LaunchedEffect(Unit) {
        s = Moteur.lire<AudioSettings?>(null) { audioSettings() }
        dossiers = Moteur.lire(emptyList()) { libraryFolders() }
        dossierParoles = Moteur.lire<String?>(null) { lyricsFolder() }
        verifier = Moteur.lire<String?>(null) { getSetting(Moteur.REGLAGE_VERIFIER) } != "0"
        cache = Moteur.lire(0L) { artworkCacheBytes().toLong() }
    }

    fun maj(f: (AudioSettings) -> AudioSettings) {
        val actuel = s ?: return
        val n = f(actuel)
        s = n
        Moteur.modifier { setAudioSettings(n) }
    }

    fun enregistrerDossiers(liste: List<String>) {
        dossiers = liste
        Moteur.modifier {
            setLibraryFolders(liste)
            startScan(false)
        }
    }

    val ajoutDossier = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
        uri?.let { dossierOuErreur(it) }?.let { if (it !in dossiers) enregistrerDossiers(dossiers + it) }
    }
    val choixParoles = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
        uri?.let { dossierOuErreur(it) }?.let { p ->
            dossierParoles = p
            Moteur.modifier { setLyricsFolder(p) }
        }
    }

    aRetirer?.let { d ->
        DialogueConfirmation(
            tr(R.string.remove_folder_q),
            tr(R.string.remove_folder_text, d),
            tr(R.string.remove),
        ) { ok ->
            aRetirer = null
            if (ok) enregistrerDossiers(dossiers - d)
        }
    }

    Column(Modifier.fillMaxSize()) {
        BarreRetour(tr(R.string.settings))
        val r = s ?: return@Column
        LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 32.dp)) {
            // ---------------- Bibliothèque ----------------
            item { TitreSection(tr(R.string.library)) }
            items(dossiers) { d ->
                Row(Modifier.padding(start = MargeEcran), verticalAlignment = Alignment.CenterVertically) {
                    Icon(Icons.Rounded.Folder, null, tint = MaterialTheme.colorScheme.secondary)
                    Spacer(Modifier.width(12.dp))
                    Text(d, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
                    IconButton(onClick = { aRetirer = d }) { Icon(Icons.Rounded.Close, tr(R.string.remove_this_folder)) }
                }
            }
            item {
                Row(Modifier.padding(horizontal = MargeEcran, vertical = 4.dp)) {
                    OutlinedButton(onClick = { ajoutDossier.launch(null) }) {
                        Icon(Icons.Rounded.CreateNewFolder, null)
                        Spacer(Modifier.width(8.dp))
                        Text(tr(R.string.add_folder))
                    }
                }
            }
            item {
                val a = analyse
                val etat = when (a) {
                    is EtatAnalyse.EnCours -> if (a.total > 0) tr(R.string.scan_running, a.fait, a.total) else tr(R.string.library_scanning)
                    is EtatAnalyse.Terminee ->
                        listOfNotNull(
                            tr(R.string.scan_last, a.resume.added, a.resume.updated, a.resume.removed, a.resume.total),
                            dossiersIndisponibles(a.resume),
                        ).joinToString("\n")
                    EtatAnalyse.Inactive -> null
                }
                LigneLien(tr(R.string.scan_new), etat) { Moteur.lancer { startScan(false) } }
                LigneLien(tr(R.string.rescan_all), tr(R.string.rescan_all_desc)) { Moteur.lancer { startScan(true) } }
                if (a is EtatAnalyse.EnCours) {
                    LigneLien(tr(R.string.scan_stop), null) { Moteur.lancer { cancelScan() } }
                }
                LigneInterrupteur(tr(R.string.scan_on_start), tr(R.string.scan_on_start_desc), verifier) { v ->
                    verifier = v
                    Moteur.modifier { putSetting(Moteur.REGLAGE_VERIFIER, if (v) "1" else "0") }
                }
                if (!accesCompletAccorde()) {
                    LigneLien(
                        tr(R.string.all_files_access),
                        tr(R.string.all_files_access_desc),
                    ) { ctx.startActivity(intentionAccesComplet(ctx)) }
                }
                LigneLien(tr(R.string.lyrics_folder), dossierParoles ?: tr(R.string.lyrics_folder_none)) { choixParoles.launch(null) }
                if (dossierParoles != null) {
                    LigneLien(tr(R.string.lyrics_folder_clear), null) {
                        dossierParoles = null
                        Moteur.modifier { setLyricsFolder(null) }
                    }
                }
            }

            // ---------------- Lecture ----------------
            item { HorizontalDivider(); TitreSection(tr(R.string.playback)) }
            item {
                LigneChoix(
                    tr(R.string.tap_action),
                    listOf(
                        TapAction.MORCEAU_SEUL to tr(R.string.tap_only),
                        TapAction.SUITE_DE_LA_LISTE to tr(R.string.tap_rest),
                    ),
                    r.tapAction,
                ) { v -> maj { it.copy(tapAction = v) } }
                Text(
                    tr(R.string.tap_action_desc),
                    Modifier.padding(horizontal = MargeEcran),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                LigneInterrupteur(tr(R.string.gapless), tr(R.string.gapless_desc), r.gapless) { v ->
                    maj { it.copy(gapless = v) }
                }
                LigneCurseur(
                    tr(R.string.crossfade),
                    r.crossfadeMs.toFloat() / 1000f,
                    0f..12f,
                    11,
                    { if (it < 0.5f) tr(R.string.disabled) else "${it.roundToInt()} s" },
                ) { v -> maj { it.copy(crossfadeMs = (v.roundToInt() * 1000).toUInt()) } }
                LigneInterrupteur(tr(R.string.crossfade_skip_albums), tr(R.string.crossfade_skip_albums_desc), r.crossfadeSkipAlbums) { v ->
                    maj { it.copy(crossfadeSkipAlbums = v) }
                }
                LigneInterrupteur(tr(R.string.fade_on_pause), tr(R.string.fade_on_pause_desc), r.fadeOnPause) { v ->
                    maj { it.copy(fadeOnPause = v) }
                }
                LigneInterrupteur(tr(R.string.power_saving), tr(R.string.power_saving_desc), r.powerSaving) { v ->
                    maj { it.copy(powerSaving = v) }
                }
                LigneCurseur(
                    tr(R.string.latency_comp),
                    r.latencyCompensationMs.toFloat(),
                    -200f..500f,
                    69,
                    { v ->
                        val ms = (v / 10f).roundToInt() * 10
                        if (ms == 0) tr(R.string.none_f) else String.format(Locale.getDefault(), "%+d ms", ms)
                    },
                ) { v -> maj { it.copy(latencyCompensationMs = (v / 10f).roundToInt() * 10) } }
                Text(
                    tr(R.string.latency_comp_desc),
                    Modifier.padding(horizontal = MargeEcran),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }

            // ---------------- Volume ----------------
            item { HorizontalDivider(); TitreSection(tr(R.string.volume_normalization)) }
            item {
                LigneChoix(
                    "ReplayGain",
                    listOf(
                        ReplayGainMode.DESACTIVE to tr(R.string.disabled),
                        ReplayGainMode.PISTE to tr(R.string.rg_track),
                        ReplayGainMode.ALBUM to tr(R.string.rg_album),
                        ReplayGainMode.AUTO to tr(R.string.rg_auto),
                    ),
                    r.replaygainMode,
                ) { v -> maj { it.copy(replaygainMode = v) } }
                LigneCurseur(tr(R.string.preamp), r.replaygainPreampDb, -15f..15f, 59, ::db) { v ->
                    maj { it.copy(replaygainPreampDb = v) }
                }
                LigneCurseur(tr(R.string.rg_fallback), r.replaygainFallbackDb, -15f..0f, 29, ::db) { v ->
                    maj { it.copy(replaygainFallbackDb = v) }
                }
                LigneInterrupteur(tr(R.string.rg_clip), tr(R.string.rg_clip_desc), r.replaygainClipProtection) { v ->
                    maj { it.copy(replaygainClipProtection = v) }
                }
            }

            // ---------------- Égaliseur et casque ----------------
            item { HorizontalDivider(); TitreSection(tr(R.string.eq_and_headphones)) }
            item {
                LigneLien(tr(R.string.parametric_eq), if (r.eqEnabled) tr(R.string.eq_enabled_with, nomPrereglage(r.eqPreset)) else tr(R.string.disabled)) {
                    nav.navigate(Routes.EGALISEUR)
                }
                LigneChoix(
                    tr(R.string.crossfeed),
                    listOf(
                        CrossfeedLevel.DESACTIVE to tr(R.string.disabled),
                        CrossfeedLevel.LEGER to tr(R.string.cf_light),
                        CrossfeedLevel.MOYEN to tr(R.string.cf_medium),
                        CrossfeedLevel.FORT to tr(R.string.cf_strong),
                    ),
                    r.crossfeed,
                ) { v -> maj { it.copy(crossfeed = v) } }
                LigneInterrupteur(
                    tr(R.string.binaural),
                    tr(R.string.binaural_desc),
                    r.headphoneVirtualizer,
                ) { v -> maj { it.copy(headphoneVirtualizer = v) } }
                LigneInterrupteur(
                    tr(R.string.limiter),
                    tr(R.string.limiter_desc),
                    r.limiter,
                ) { v -> maj { it.copy(limiter = v) } }
            }

            // ---------------- Son immersif ----------------
            item { HorizontalDivider(); TitreSection(tr(R.string.immersive_dolby)) }
            item {
                val c = caps
                val spatial = when {
                    c == null -> null
                    !c.spatializerAvailable -> tr(R.string.spatial_unsupported)
                    !c.spatializerEnabled -> tr(R.string.spatial_disabled)
                    c.headTracking -> tr(R.string.spatial_head_tracking)
                    else -> tr(R.string.active)
                }
                // L'état d'Android, puis ce que l'application lui confie.
                LigneInterrupteur(
                    tr(R.string.spatial_audio),
                    listOfNotNull(spatial, tr(R.string.spatial_audio_desc)).joinToString("\n"),
                    r.spatialAudio,
                ) { v -> maj { it.copy(spatialAudio = v) } }
                val dolby = c?.hwDecoders?.map { it.mime.removePrefix("audio/").uppercase() }?.distinct()?.joinToString(", ")
                LigneInterrupteur(
                    tr(R.string.hw_dolby),
                    if (dolby.isNullOrEmpty()) tr(R.string.hw_dolby_none) else tr(R.string.hw_dolby_found, dolby),
                    r.preferHwDolby,
                ) { v -> maj { it.copy(preferHwDolby = v) } }
                val pt = c?.passthroughFormats?.joinToString(", ") { it.uppercase() }
                LigneInterrupteur(
                    tr(R.string.passthrough),
                    when {
                        Build.VERSION.SDK_INT < 34 -> tr(R.string.requires_android14)
                        pt.isNullOrEmpty() -> tr(R.string.passthrough_none)
                        else -> tr(R.string.passthrough_formats, pt)
                    },
                    r.passthrough,
                    actif = Build.VERSION.SDK_INT >= 34,
                ) { v -> maj { it.copy(passthrough = v) } }
            }

            // ---------------- Haute résolution ----------------
            item { HorizontalDivider(); TitreSection(tr(R.string.smart_high_res)) }
            item {
                Text(
                    tr(R.string.hires_desc),
                    Modifier.padding(horizontal = MargeEcran, vertical = 4.dp),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                LigneChoix(
                    tr(R.string.max_rate),
                    listOf(0u to tr(R.string.no_limit), 48000u to "48 kHz", 96000u to "96 kHz", 192000u to "192 kHz", 384000u to "384 kHz"),
                    r.maxSampleRate,
                ) { v -> maj { it.copy(maxSampleRate = v) } }
                LigneChoix(
                    tr(R.string.output_rate),
                    listOf(
                        0u to tr(R.string.native_rate),
                        44100u to tr(R.string.fixed_44),
                        48000u to tr(R.string.fixed_48),
                        88200u to tr(R.string.fixed_88),
                        96000u to tr(R.string.fixed_96),
                        176400u to tr(R.string.fixed_176),
                        192000u to tr(R.string.fixed_192),
                    ),
                    r.fixedSampleRate,
                ) { v -> maj { it.copy(fixedSampleRate = v) } }
                LigneChoix(
                    tr(R.string.dsd_playback),
                    listOf(DsdMode.PCM to tr(R.string.dsd_pcm), DsdMode.DOP to tr(R.string.dsd_dop)),
                    r.dsdMode,
                ) { v -> maj { it.copy(dsdMode = v) } }
                LigneInterrupteur(
                    tr(R.string.usb_bitperfect),
                    if (Build.VERSION.SDK_INT >= 34) tr(R.string.usb_bitperfect_desc) else tr(R.string.requires_android14),
                    r.bitPerfectUsb,
                    actif = Build.VERSION.SDK_INT >= 34,
                ) { v -> maj { it.copy(bitPerfectUsb = v) } }
                LigneInterrupteur(
                    tr(R.string.exclusive_mode),
                    tr(R.string.exclusive_mode_desc),
                    r.exclusiveMode,
                ) { v -> maj { it.copy(exclusiveMode = v) } }
                caps?.let { c ->
                    Text(
                        tr(R.string.current_output, c.outputName) +
                            (if (c.maxSampleRate > 0u) tr(R.string.output_up_to, c.maxSampleRate / 1000u) else "") +
                            tr(R.string.output_channels, c.maxChannels),
                        Modifier.padding(horizontal = MargeEcran, vertical = 8.dp),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }

            // ---------------- Affichage et mode OLED ----------------
            affichage?.let { a ->
                item { HorizontalDivider(); TitreSection(tr(R.string.display)) }
                item {
                    LigneInterrupteur(
                        tr(R.string.full_screen),
                        tr(R.string.full_screen_desc),
                        a.fullScreen,
                    ) { v -> Moteur.majAffichage { it.copy(fullScreen = v) } }
                }
                item { HorizontalDivider(); TitreSection(tr(R.string.oled_mode)) }
                item {
                    Text(
                        tr(R.string.oled_desc),
                        Modifier.padding(horizontal = MargeEcran, vertical = 4.dp),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    LigneInterrupteur(
                        tr(R.string.oled_artwork),
                        tr(R.string.oled_artwork_desc),
                        a.oledArtwork,
                    ) { v -> Moteur.majAffichage { it.copy(oledArtwork = v) } }
                    LigneInterrupteur(tr(R.string.show_lyrics), tr(R.string.oled_lyrics_desc), a.oledLyrics) { v ->
                        Moteur.majAffichage { it.copy(oledLyrics = v) }
                    }
                    LigneInterrupteur(tr(R.string.oled_clock), null, a.oledClock) { v ->
                        Moteur.majAffichage { it.copy(oledClock = v) }
                    }
                    LigneInterrupteur(
                        tr(R.string.oled_seek),
                        tr(R.string.oled_seek_desc),
                        a.oledSeek,
                    ) { v -> Moteur.majAffichage { it.copy(oledSeek = v) } }
                    LigneChoix(
                        tr(R.string.burn_in),
                        listOf(
                            BurnInProtection.DESACTIVEE to tr(R.string.disabled_f),
                            BurnInProtection.LEGERE to tr(R.string.burn_in_light),
                            BurnInProtection.RENFORCEE to tr(R.string.burn_in_strong),
                        ),
                        a.oledBurnIn,
                    ) { v -> Moteur.majAffichage { it.copy(oledBurnIn = v) } }
                    Text(
                        when (a.oledBurnIn) {
                            BurnInProtection.DESACTIVEE ->
                                tr(R.string.burn_in_off_desc)
                            BurnInProtection.LEGERE ->
                                tr(R.string.burn_in_light_desc)
                            BurnInProtection.RENFORCEE ->
                                tr(R.string.burn_in_strong_desc)
                        },
                        Modifier.padding(horizontal = MargeEcran, vertical = 4.dp),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    val vue = LocalView.current
                    val ecran = remember(vue) { vue.display }
                    val frequences = remember(ecran) { ecran?.let { frequencesEcran(it) } }
                    val ips = a.oledFrameRate.toInt().coerceIn(1, 60)
                    LigneInterrupteur(
                        tr(R.string.limit_fps),
                        if (a.oledLimitFrameRate) {
                            tr(R.string.fps_limited, trn(R.plurals.n_fps, ips))
                        } else {
                            tr(R.string.fps_default, frequences?.let { tr(R.string.fps_up_to, it.second.roundToInt()) } ?: "")
                        },
                        a.oledLimitFrameRate,
                    ) { v -> Moteur.majAffichage { it.copy(oledLimitFrameRate = v) } }
                    if (a.oledLimitFrameRate) {
                        LigneCurseur(
                            tr(R.string.fps),
                            ips.toFloat(),
                            1f..60f,
                            58,
                            { v -> v.roundToInt().toString() },
                        ) { v -> Moteur.majAffichage { it.copy(oledFrameRate = v.roundToInt().coerceIn(1, 60).toUInt()) } }
                        val mode = remember(ecran, ips) { ecran?.let { modePourCadence(it, ips) } }
                        val annoncees = remember(ecran) { ecran?.let { frequencesAnnoncees(it) }.orEmpty() }
                        mode?.let { m ->
                            // Ce que l'application demande, et ce que l'écran annonce : le
                            // système reste maître de la fréquence réelle.
                            val texte = tr(
                                R.string.fps_explain,
                                trn(R.plurals.n_fps, ips),
                                m.refreshRate.roundToInt(),
                                annoncees.joinToString(", "),
                            )
                            Text(
                                texte,
                                Modifier.padding(horizontal = MargeEcran, vertical = 6.dp),
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }
            }

            // ---------------- Arrière-plan ----------------
            item { HorizontalDivider(); TitreSection(tr(R.string.background_playback)) }
            item { SectionArrierePlan() }

            // ---------------- Stockage ----------------
            item { HorizontalDivider(); TitreSection(tr(R.string.storage)) }
            item {
                LigneLien(tr(R.string.clear_art_cache), tr(R.string.uses_space, formatOctets(cache))) {
                    Moteur.lancer {
                        clearArtworkCache()
                        CachePochettes.vider()
                        cache = artworkCacheBytes().toLong()
                    }
                }
            }

            // ---------------- À propos ----------------
            item { HorizontalDivider(); TitreSection(tr(R.string.about)) }
            item {
                Text(
                    tr(R.string.about_text, BuildConfig.VERSION_NAME, BuildConfig.VERSION_CODE),
                    Modifier.padding(horizontal = MargeEcran),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}
