package fr.audiophile.lecteur.ui.ecrans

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
import androidx.compose.foundation.selection.selectable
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
import fr.audiophile.lecteur.ui.accesCompletAccorde
import fr.audiophile.lecteur.ui.cheminDepuisArbre
import fr.audiophile.lecteur.ui.components.CachePochettes
import fr.audiophile.lecteur.ui.components.LocalNav
import fr.audiophile.lecteur.ui.components.pluriel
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
            .clickable(enabled = actif) { onChange(!coche) }
            .padding(horizontal = MargeEcran, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(titre, style = MaterialTheme.typography.bodyLarge, color = if (actif) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.onSurfaceVariant)
            sousTitre?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant) }
        }
        Spacer(Modifier.width(12.dp))
        Switch(checked = coche, onCheckedChange = onChange, enabled = actif)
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
                Column {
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
            confirmButton = { TextButton(onClick = { ouvert = false }) { Text("Fermer") } },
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
        Slider(value = v, onValueChange = { v = it }, valueRange = plage, steps = pas, onValueChangeFinished = { onFin(v) })
    }
}

private fun db(v: Float) = String.format(Locale.FRANCE, "%+.1f dB", v)

@Composable
fun EcranReglages() {
    val nav = LocalNav.current
    val ctx = LocalContext.current
    var s by remember { mutableStateOf<AudioSettings?>(null) }
    var dossiers by remember { mutableStateOf<List<String>>(emptyList()) }
    var dossierParoles by remember { mutableStateOf<String?>(null) }
    var cache by remember { mutableStateOf(0L) }
    val analyse by Moteur.analyse.collectAsState()
    val affichage by Moteur.affichage.collectAsState()
    val caps by produceState<DeviceCaps?>(null) { value = withContext(Dispatchers.IO) { Capacites.interroger(ctx) } }

    LaunchedEffect(Unit) {
        s = Moteur.lire<AudioSettings?>(null) { audioSettings() }
        dossiers = Moteur.lire(emptyList()) { libraryFolders() }
        dossierParoles = Moteur.lire<String?>(null) { lyricsFolder() }
        cache = Moteur.lire(0L) { artworkCacheBytes().toLong() }
    }

    fun maj(f: (AudioSettings) -> AudioSettings) {
        val actuel = s ?: return
        val n = f(actuel)
        s = n
        Moteur.lancer { setAudioSettings(n) }
    }

    fun enregistrerDossiers(liste: List<String>) {
        dossiers = liste
        Moteur.lancer {
            setLibraryFolders(liste)
            startScan(false)
        }
    }

    val ajoutDossier = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
        uri?.let { cheminDepuisArbre(it) }?.let { if (it !in dossiers) enregistrerDossiers(dossiers + it) }
    }
    val choixParoles = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
        uri?.let { cheminDepuisArbre(it) }?.let { p ->
            dossierParoles = p
            Moteur.lancer { setLyricsFolder(p) }
        }
    }

    Column(Modifier.fillMaxSize()) {
        BarreRetour("Réglages")
        val r = s ?: return@Column
        LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 32.dp)) {
            // ---------------- Bibliothèque ----------------
            item { TitreSection("Bibliothèque") }
            items(dossiers) { d ->
                Row(Modifier.padding(start = MargeEcran), verticalAlignment = Alignment.CenterVertically) {
                    Icon(Icons.Rounded.Folder, null, tint = MaterialTheme.colorScheme.secondary)
                    Spacer(Modifier.width(12.dp))
                    Text(d, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
                    IconButton(onClick = { enregistrerDossiers(dossiers - d) }) { Icon(Icons.Rounded.Close, "Retirer ce dossier") }
                }
            }
            item {
                Row(Modifier.padding(horizontal = MargeEcran, vertical = 4.dp)) {
                    OutlinedButton(onClick = { ajoutDossier.launch(null) }) {
                        Icon(Icons.Rounded.CreateNewFolder, null)
                        Spacer(Modifier.width(8.dp))
                        Text("Ajouter un dossier")
                    }
                }
            }
            item {
                val a = analyse
                val etat = when (a) {
                    is EtatAnalyse.EnCours -> "Analyse en cours : ${a.fait} / ${a.total}"
                    is EtatAnalyse.Terminee -> "Dernière analyse : ${a.resume.added} ajoutés, ${a.resume.updated} mis à jour, " +
                        "${a.resume.removed} supprimés (${a.resume.total} au total)"
                    EtatAnalyse.Inactive -> null
                }
                LigneLien("Rechercher les nouveaux morceaux", etat) { Moteur.lancer { startScan(false) } }
                LigneLien("Réanalyser toute la bibliothèque", "Relit les étiquettes de tous les fichiers") { Moteur.lancer { startScan(true) } }
                if (a is EtatAnalyse.EnCours) {
                    LigneLien("Interrompre l'analyse", null) { Moteur.lancer { cancelScan() } }
                }
                if (!accesCompletAccorde()) {
                    LigneLien(
                        "Accès à tous les fichiers",
                        "Nécessaire pour lire les fichiers .lrc et .cue sur Android 11 et plus",
                    ) { ctx.startActivity(intentionAccesComplet(ctx)) }
                }
                LigneLien("Dossier de paroles", dossierParoles ?: "Aucun (paroles à côté des fichiers)") { choixParoles.launch(null) }
                if (dossierParoles != null) {
                    LigneLien("Ne plus utiliser de dossier de paroles", null) {
                        dossierParoles = null
                        Moteur.lancer { setLyricsFolder(null) }
                    }
                }
            }

            // ---------------- Lecture ----------------
            item { HorizontalDivider(); TitreSection("Lecture") }
            item {
                LigneChoix(
                    "En touchant un morceau",
                    listOf(
                        TapAction.MORCEAU_SEUL to "Lire uniquement ce morceau",
                        TapAction.SUITE_DE_LA_LISTE to "Lire ce morceau puis la suite de la liste",
                    ),
                    r.tapAction,
                ) { v -> maj { it.copy(tapAction = v) } }
                Text(
                    "S'applique aux titres, favoris, résultats de recherche et à l'accueil. Dans un album, une playlist, " +
                        "un dossier, un genre ou chez un artiste, la lecture se poursuit toujours avec la suite.",
                    Modifier.padding(horizontal = MargeEcran),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                LigneInterrupteur("Lecture sans blanc", "Enchaîne les morceaux sans silence (albums live, classique)", r.gapless) { v ->
                    maj { it.copy(gapless = v) }
                }
                LigneCurseur(
                    "Fondu enchaîné",
                    r.crossfadeMs.toFloat() / 1000f,
                    0f..12f,
                    11,
                    { if (it < 0.5f) "Désactivé" else "${it.roundToInt()} s" },
                ) { v -> maj { it.copy(crossfadeMs = (v.roundToInt() * 1000).toUInt()) } }
                LigneInterrupteur("Pas de fondu au sein d'un album", "Conserve les transitions voulues par l'artiste", r.crossfadeSkipAlbums) { v ->
                    maj { it.copy(crossfadeSkipAlbums = v) }
                }
                LigneInterrupteur("Fondu à la pause et à la reprise", "Évite les claquements", r.fadeOnPause) { v ->
                    maj { it.copy(fadeOnPause = v) }
                }
                LigneCurseur(
                    "Compensation de latence",
                    r.latencyCompensationMs.toFloat(),
                    -200f..500f,
                    69,
                    { v ->
                        val ms = (v / 10f).roundToInt() * 10
                        if (ms == 0) "Aucune" else String.format(Locale.FRANCE, "%+d ms", ms)
                    },
                ) { v -> maj { it.copy(latencyCompensationMs = (v / 10f).roundToInt() * 10) } }
                Text(
                    "Décale la barre de progression et les paroles si le son sort plus tard (valeur positive) ou plus tôt " +
                        "que ce que mesure le système, par exemple avec certains casques Bluetooth ou l'audio spatial. " +
                        "Laissez « Aucune » si les paroles sont synchronisées. La latence mesurée figure dans le trajet du signal.",
                    Modifier.padding(horizontal = MargeEcran),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }

            // ---------------- Volume ----------------
            item { HorizontalDivider(); TitreSection("Normalisation du volume") }
            item {
                LigneChoix(
                    "ReplayGain",
                    listOf(
                        ReplayGainMode.DESACTIVE to "Désactivé",
                        ReplayGainMode.PISTE to "Par morceau",
                        ReplayGainMode.ALBUM to "Par album",
                        ReplayGainMode.AUTO to "Automatique (album si lu dans l'ordre)",
                    ),
                    r.replaygainMode,
                ) { v -> maj { it.copy(replaygainMode = v) } }
                LigneCurseur("Préamplification", r.replaygainPreampDb, -15f..15f, 59, ::db) { v ->
                    maj { it.copy(replaygainPreampDb = v) }
                }
                LigneCurseur("Gain des morceaux sans étiquette", r.replaygainFallbackDb, -15f..0f, 29, ::db) { v ->
                    maj { it.copy(replaygainFallbackDb = v) }
                }
                LigneInterrupteur("Prévention de l'écrêtage", "Limite le gain selon la crête mesurée", r.replaygainClipProtection) { v ->
                    maj { it.copy(replaygainClipProtection = v) }
                }
            }

            // ---------------- Égaliseur et casque ----------------
            item { HorizontalDivider(); TitreSection("Égaliseur et casque") }
            item {
                LigneLien("Égaliseur paramétrique", if (r.eqEnabled) "Activé · ${r.eqPreset}" else "Désactivé") {
                    nav.navigate(Routes.EGALISEUR)
                }
                LigneChoix(
                    "Crossfeed (casque)",
                    listOf(
                        CrossfeedLevel.DESACTIVE to "Désactivé",
                        CrossfeedLevel.LEGER to "Léger",
                        CrossfeedLevel.MOYEN to "Moyen",
                        CrossfeedLevel.FORT to "Fort",
                    ),
                    r.crossfeed,
                ) { v -> maj { it.copy(crossfeed = v) } }
                LigneInterrupteur(
                    "Virtualisation binaurale",
                    "Restitue le 5.1, 7.1 et Dolby Atmos au casque lorsque l'audio spatial d'Android est indisponible",
                    r.headphoneVirtualizer,
                ) { v -> maj { it.copy(headphoneVirtualizer = v) } }
                LigneInterrupteur(
                    "Limiteur anti-saturation",
                    "N'agit que si l'égaliseur ou le gain dépassent 0 dBFS",
                    r.limiter,
                ) { v -> maj { it.copy(limiter = v) } }
            }

            // ---------------- Son immersif ----------------
            item { HorizontalDivider(); TitreSection("Son immersif et Dolby") }
            item {
                val c = caps
                val spatial = when {
                    c == null -> null
                    !c.spatializerAvailable -> "Non pris en charge par cet appareil"
                    !c.spatializerEnabled -> "Disponible, désactivé dans les réglages Android"
                    c.headTracking -> "Actif, avec suivi des mouvements de la tête"
                    else -> "Actif"
                }
                LigneInterrupteur("Audio spatial Android", spatial, r.spatialAudio) { v -> maj { it.copy(spatialAudio = v) } }
                val dolby = c?.hwDecoders?.map { it.mime.removePrefix("audio/").uppercase() }?.distinct()?.joinToString(", ")
                LigneInterrupteur(
                    "Décodage Dolby matériel",
                    if (dolby.isNullOrEmpty()) "Aucun décodeur matériel détecté : décodage logiciel" else "Décodeurs détectés : $dolby",
                    r.preferHwDolby,
                ) { v -> maj { it.copy(preferHwDolby = v) } }
                val pt = c?.passthroughFormats?.joinToString(", ") { it.uppercase() }
                LigneInterrupteur(
                    "Passthrough HDMI / USB",
                    when {
                        Build.VERSION.SDK_INT < 34 -> "Nécessite Android 14"
                        pt.isNullOrEmpty() -> "Envoie le flux Dolby/DTS à l'amplificateur. Aucun format accepté par la sortie actuelle"
                        else -> "Formats acceptés par la sortie : $pt"
                    },
                    r.passthrough,
                    actif = Build.VERSION.SDK_INT >= 34,
                ) { v -> maj { it.copy(passthrough = v) } }
            }

            // ---------------- Haute résolution ----------------
            item { HorizontalDivider(); TitreSection("Haute résolution") }
            item {
                Text(
                    "Chaque morceau est envoyé à sa fréquence et à sa résolution d'origine. L'application ne rééchantillonne " +
                        "que si la sortie refuse cette fréquence ; l'inspecteur du trajet du signal indique où a lieu une éventuelle conversion.",
                    Modifier.padding(horizontal = MargeEcran, vertical = 4.dp),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                LigneChoix(
                    "Fréquence d'échantillonnage maximale",
                    listOf(0u to "Aucune limite (fréquence native)", 48000u to "48 kHz", 96000u to "96 kHz", 192000u to "192 kHz", 384000u to "384 kHz"),
                    r.maxSampleRate,
                ) { v -> maj { it.copy(maxSampleRate = v) } }
                LigneChoix(
                    "Fréquence de sortie",
                    listOf(
                        0u to "Native (fréquence de chaque morceau)",
                        44100u to "44,1 kHz fixe",
                        48000u to "48 kHz fixe",
                        88200u to "88,2 kHz fixe",
                        96000u to "96 kHz fixe",
                        176400u to "176,4 kHz fixe",
                        192000u to "192 kHz fixe",
                    ),
                    r.fixedSampleRate,
                ) { v -> maj { it.copy(fixedSampleRate = v) } }
                LigneChoix(
                    "Lecture DSD",
                    listOf(DsdMode.PCM to "Conversion PCM haute résolution", DsdMode.DOP to "DSD natif (DoP) vers DAC USB"),
                    r.dsdMode,
                ) { v -> maj { it.copy(dsdMode = v) } }
                LigneInterrupteur(
                    "Mode bit-perfect USB",
                    if (Build.VERSION.SDK_INT >= 34) "Contourne le mixeur Android vers un DAC USB (Android 14+)" else "Nécessite Android 14",
                    r.bitPerfectUsb,
                    actif = Build.VERSION.SDK_INT >= 34,
                ) { v -> maj { it.copy(bitPerfectUsb = v) } }
                LigneInterrupteur(
                    "Mode exclusif (MMAP)",
                    "Accès direct au matériel, sans mixeur, lorsque le pilote le permet (fréquence imposée par le matériel)",
                    r.exclusiveMode,
                ) { v -> maj { it.copy(exclusiveMode = v) } }
                caps?.let { c ->
                    Text(
                        "Sortie actuelle : ${c.outputName}" +
                            (if (c.maxSampleRate > 0u) " · jusqu'à ${c.maxSampleRate / 1000u} kHz" else "") +
                            " · ${c.maxChannels} canaux",
                        Modifier.padding(horizontal = MargeEcran, vertical = 8.dp),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }

            // ---------------- Affichage et mode OLED ----------------
            affichage?.let { a ->
                item { HorizontalDivider(); TitreSection("Affichage") }
                item {
                    LigneInterrupteur(
                        "Plein écran",
                        "Masque la barre d'état et la barre de navigation dans toute l'application. " +
                            "Balayer depuis un bord de l'écran les fait réapparaître un instant.",
                        a.fullScreen,
                    ) { v -> Moteur.majAffichage { it.copy(fullScreen = v) } }
                }
                item { HorizontalDivider(); TitreSection("Mode OLED") }
                item {
                    Text(
                        "Écran de lecture minimal sur fond noir, à ouvrir depuis le lecteur. Il reste allumé " +
                            "pendant la lecture, et 5 minutes après une pause.",
                        Modifier.padding(horizontal = MargeEcran, vertical = 4.dp),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    LigneInterrupteur(
                        "Afficher la pochette",
                        "Réduite et atténuée. Une image allume beaucoup de pixels : désactivée, la batterie dure plus longtemps.",
                        a.oledArtwork,
                    ) { v -> Moteur.majAffichage { it.copy(oledArtwork = v) } }
                    LigneInterrupteur("Afficher les paroles", "Ligne en cours des paroles synchronisées", a.oledLyrics) { v ->
                        Moteur.majAffichage { it.copy(oledLyrics = v) }
                    }
                    LigneInterrupteur("Afficher l'heure", null, a.oledClock) { v ->
                        Moteur.majAffichage { it.copy(oledClock = v) }
                    }
                    LigneInterrupteur(
                        "Se déplacer dans la barre de progression",
                        "Toucher ou glisser le long de la barre pour changer de position",
                        a.oledSeek,
                    ) { v -> Moteur.majAffichage { it.copy(oledSeek = v) } }
                    LigneChoix(
                        "Protection contre le marquage",
                        listOf(
                            BurnInProtection.DESACTIVEE to "Désactivée",
                            BurnInProtection.LEGERE to "Légère (2 dp au plus, contenu centré)",
                            BurnInProtection.RENFORCEE to "Renforcée (dérive lente, commandes masquées au repos, gris plus sombres)",
                        ),
                        a.oledBurnIn,
                    ) { v -> Moteur.majAffichage { it.copy(oledBurnIn = v) } }
                    Text(
                        when (a.oledBurnIn) {
                            BurnInProtection.DESACTIVEE ->
                                "Le contenu reste immobile. Sans risque si le mode OLED ne reste affiché que quelques minutes."
                            BurnInProtection.LEGERE ->
                                "Le contenu se décale de 2 dp au plus à chaque morceau et toutes les 2 minutes : invisible, " +
                                    "il reste centré, et les contours ne marquent pas toujours les mêmes pixels."
                            BurnInProtection.RENFORCEE ->
                                "Pour un écran allumé des heures (support, nuit) : le contenu dérive lentement et sans cesse, " +
                                    "jusqu'à 16 dp du centre, sans image supplémentaire ; les commandes disparaissent après 10 s " +
                                    "sans toucher (un toucher les rappelle) ; les gris sont plus sombres."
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
                        "Limiter la fréquence d'image",
                        if (a.oledLimitFrameRate) {
                            "Au plus ${pluriel(ips, "image")} par seconde : moins de calcul et d'énergie"
                        } else {
                            "Fréquence par défaut du téléphone" +
                                (frequences?.let { " (jusqu'à ${it.second.roundToInt()} Hz)" } ?: "") +
                                " : défilement fluide, consommation plus élevée"
                        },
                        a.oledLimitFrameRate,
                    ) { v -> Moteur.majAffichage { it.copy(oledLimitFrameRate = v) } }
                    if (a.oledLimitFrameRate) {
                        LigneCurseur(
                            "Images par seconde",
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
                            val texte = "L'application ne produit que ${pluriel(ips, "image")} par seconde et demande " +
                                "${m.refreshRate.roundToInt()} Hz à l'écran (fréquences annoncées par le téléphone : " +
                                "${annoncees.joinToString(", ")} Hz). Le système garde le dernier mot : une dalle LTPO " +
                                "descend seule jusqu'à 1 Hz entre deux images, et HyperOS peut la relever brièvement " +
                                "à chaque nouvelle image."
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
            item { HorizontalDivider(); TitreSection("Lecture en arrière-plan") }
            item { SectionArrierePlan() }

            // ---------------- Stockage ----------------
            item { HorizontalDivider(); TitreSection("Stockage") }
            item {
                LigneLien("Vider le cache des pochettes", "Occupe ${formatOctets(cache)}") {
                    CachePochettes.vider()
                    Moteur.lancer {
                        clearArtworkCache()
                        cache = artworkCacheBytes().toLong()
                    }
                }
            }

            // ---------------- À propos ----------------
            item { HorizontalDivider(); TitreSection("À propos") }
            item {
                Text(
                    "Lecteur Audiophile ${BuildConfig.VERSION_NAME} (version ${BuildConfig.VERSION_CODE})\n" +
                        "Moteur de lecture en Rust inspiré de mpv, décodage FFmpeg et MediaCodec, sortie AAudio.\n" +
                        "Composants sous licence LGPL 2.1 ou ultérieure (mpv, FFmpeg).",
                    Modifier.padding(horizontal = MargeEcran),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}
