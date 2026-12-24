package fr.audiophile.lecteur.ui.components

import fr.audiophile.lecteur.R
import fr.audiophile.lecteur.tr
import fr.audiophile.lecteur.trn
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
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
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.PlaylistAdd
import androidx.compose.material.icons.automirrored.rounded.PlaylistPlay
import androidx.compose.material.icons.automirrored.rounded.QueueMusic
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Album
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.Favorite
import androidx.compose.material.icons.rounded.FavoriteBorder
import androidx.compose.material.icons.rounded.FileUpload
import androidx.compose.material.icons.rounded.Info
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Shuffle
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedback
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.navigation.NavHostController
import fr.audiophile.lecteur.core.AlbumInfo
import fr.audiophile.lecteur.core.MusicEngine
import fr.audiophile.lecteur.core.PlaylistInfo
import fr.audiophile.lecteur.core.SmartPlaylist
import fr.audiophile.lecteur.core.TrackInfo
import fr.audiophile.lecteur.core.TrackSet
import fr.audiophile.lecteur.engine.Moteur
import fr.audiophile.lecteur.ui.PleinEcranFenetre
import java.io.File

/** Routes de navigation. */
object Routes {
    const val BIBLIOTHEQUE = "bibliotheque"
    const val RECHERCHE = "recherche"
    const val REGLAGES = "reglages"
    const val EGALISEUR = "egaliseur"
    const val LECTURE = "lecture"
    const val OLED = "oled"
    const val ALBUM = "album/{cle}"
    const val ARTISTE = "artiste/{nom}"
    const val GENRE = "genre/{nom}"
    const val DOSSIER = "dossier?chemin={chemin}"
    const val PLAYLIST = "playlist/{id}"
    const val INTELLIGENTE = "intelligente/{type}"

    fun album(cle: String) = "album/${Uri.encode(cle)}"
    fun artiste(nom: String) = "artiste/${Uri.encode(nom)}"
    fun genre(nom: String) = "genre/${Uri.encode(nom)}"
    fun dossier(chemin: String?) = if (chemin == null) "dossier" else "dossier?chemin=${Uri.encode(chemin)}"
    fun playlist(id: Long) = "playlist/$id"
    fun intelligente(type: String) = "intelligente/$type"
}


/** Action d'un appui long : vibration brève, puis ouverture du menu. */
fun appuiLong(haptique: HapticFeedback, action: () -> Unit): () -> Unit = {
    haptique.performHapticFeedback(HapticFeedbackType.LongPress)
    action()
}

/** Ligne d'action d'un menu contextuel. */
@Composable
fun ActionMenu(icone: ImageVector, texte: String, onClick: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = 52.dp)
            .clickable(onClick = onClick)
            .padding(horizontal = 24.dp, vertical = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icone, null)
        Spacer(Modifier.width(20.dp))
        Text(texte, style = MaterialTheme.typography.bodyLarge)
    }
}

/** En-tête d'un menu contextuel : pochette, titre et détails. */
@Composable
private fun EnteteMenu(artKey: String?, titre: String, sousTitre: String, detail: String?, forme: Shape) {
    Row(Modifier.padding(horizontal = 24.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Pochette(artKey, Modifier.size(56.dp), forme = forme)
        Spacer(Modifier.width(16.dp))
        Column(Modifier.weight(1f)) {
            Text(titre, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (sousTitre.isNotEmpty()) {
                Text(sousTitre, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            if (!detail.isNullOrEmpty()) {
                Text(detail, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
    }
}

/** Menu contextuel d'un morceau (appui long ou bouton « Plus d'options »). */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun MenuMorceau(t: TrackInfo, onFermer: () -> Unit, nav: NavHostController?, extra: (@Composable (fermer: () -> Unit) -> Unit)? = null) {
    var choixPlaylist by remember { mutableStateOf(false) }
    var infos by remember { mutableStateOf(false) }
    val favoris by Moteur.favoris.collectAsState()
    val favori = t.id in favoris
    ModalBottomSheet(onDismissRequest = onFermer) {
        PleinEcranFenetre()
        // Défilement : en paysage, toutes les actions ne tiennent pas en hauteur.
        Column(
            Modifier
                .navigationBarsPadding()
                .verticalScroll(rememberScrollState()),
        ) {
            EnteteMenu(t.artKey, t.title, t.artist.ifEmpty { tr(R.string.unknown_artist) }, t.formatSummary, MaterialTheme.shapes.small)
            HorizontalDivider(Modifier.padding(vertical = 8.dp))
            if (t.id >= 0) {
                ActionMenu(Icons.AutoMirrored.Rounded.PlaylistPlay, tr(R.string.play_next)) {
                    Moteur.commander {
                        enqueue(listOf(t.id), true)
                        Moteur.informer(tr(R.string.will_play_next, t.title))
                    }
                    onFermer()
                }
                ActionMenu(Icons.AutoMirrored.Rounded.QueueMusic, tr(R.string.add_to_queue)) {
                    Moteur.commander {
                        enqueue(listOf(t.id), false)
                        Moteur.informer(tr(R.string.added_to_queue, t.title))
                    }
                    onFermer()
                }
                ActionMenu(Icons.AutoMirrored.Rounded.PlaylistAdd, tr(R.string.add_to_playlist_ellipsis)) { choixPlaylist = true }
                ActionMenu(
                    if (favori) Icons.Rounded.Favorite else Icons.Rounded.FavoriteBorder,
                    if (favori) tr(R.string.remove_favorite) else tr(R.string.add_favorite),
                ) {
                    Moteur.basculerFavori(t.id, !favori)
                    onFermer()
                }
                if (nav != null && t.albumKey.isNotEmpty()) {
                    ActionMenu(Icons.Rounded.Album, tr(R.string.go_to_album)) {
                        onFermer()
                        nav.navigate(Routes.album(t.albumKey))
                    }
                }
                if (nav != null) {
                    ActionMenu(Icons.Rounded.Person, tr(R.string.go_to_artist)) {
                        onFermer()
                        nav.navigate(Routes.artiste(t.albumArtist.ifEmpty { t.artist }.ifEmpty { tr(R.string.unknown_artist) }))
                    }
                }
            }
            extra?.invoke(onFermer)
            ActionMenu(Icons.Rounded.Info, tr(R.string.technical_info)) { infos = true }
            Spacer(Modifier.height(12.dp))
        }
    }
    if (choixPlaylist) {
        ChoixPlaylist(ajouter = { id -> addToPlaylist(id, listOf(t.id)) }) {
            choixPlaylist = false
            onFermer()
        }
    }
    if (infos) {
        InfosTechniques(t) { infos = false }
    }
}

@Composable
fun InfosTechniques(t: TrackInfo, onFermer: () -> Unit) {
    val lignes = buildList {
        add(tr(R.string.info_format) to t.codec)
        if (t.formatSummary.isNotEmpty()) add(tr(R.string.info_summary) to t.formatSummary)
        if (t.container.isNotEmpty()) add(tr(R.string.info_container) to t.container.uppercase())
        if (t.bits > 1u) add(tr(R.string.info_resolution) to tr(R.string.n_bits, t.bits.toString()))
        if (t.sampleRate > 0u) add(tr(R.string.info_rate) to "${t.sampleRate} Hz")
        add(tr(R.string.info_channels) to "${t.channels} (${t.channelLayout})")
        if (t.bitrateKbps > 0u) add(tr(R.string.info_bitrate) to "${t.bitrateKbps} kb/s")
        add(tr(R.string.info_duration) to formatDuree(t.durationMs))
        if (t.badges.isNotEmpty()) add(tr(R.string.info_quality) to t.badges.joinToString(", ") { libelleBadge(it) })
        add(tr(R.string.info_plays) to t.playCount.toString())
        add(tr(R.string.info_lyrics) to if (t.hasLyrics) tr(R.string.available) else tr(R.string.none_f))
        add(tr(R.string.info_file) to t.path)
    }
    AlertDialog(
        onDismissRequest = onFermer,
        confirmButton = { TextButton(onClick = onFermer) { Text(tr(R.string.close)) } },
        title = { Text(tr(R.string.technical_info)) },
        text = {
            LazyColumn {
                items(lignes) { (k, v) ->
                    Column(Modifier.padding(vertical = 4.dp)) {
                        Text(k, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.primary)
                        Text(v, style = MaterialTheme.typography.bodyMedium)
                    }
                }
            }
        },
    )
}

/**
 * Choix (ou création) d'une playlist. `ajouter` y verse les morceaux voulus
 * (un morceau, ou toute une collection lue dans Rust). La playlist `exclure`
 * (celle d'où l'on vient) n'est pas proposée.
 */
@Composable
fun ChoixPlaylist(
    exclure: Long? = null,
    ajouter: suspend MusicEngine.(playlist: Long) -> Unit,
    onFermer: () -> Unit,
) {
    var nouvelle by remember { mutableStateOf(false) }
    val listes by produceState<List<PlaylistInfo>>(emptyList()) {
        value = Moteur.lire(emptyList()) { playlists() }.filter { it.id != exclure }
    }
    if (nouvelle) {
        DialogueNom(tr(R.string.new_playlist), "", tr(R.string.create)) { nom ->
            if (nom != null) {
                Moteur.modifier {
                    val id = createPlaylist(nom)
                    ajouter(id)
                    Moteur.informer(tr(R.string.added_to_playlist, nom))
                }
            }
            nouvelle = false
            onFermer()
        }
        return
    }
    AlertDialog(
        onDismissRequest = onFermer,
        confirmButton = { TextButton(onClick = onFermer) { Text(tr(R.string.cancel)) } },
        title = { Text(tr(R.string.add_to_playlist)) },
        text = {
            LazyColumn(Modifier.heightIn(max = 400.dp)) {
                item {
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .clickable { nouvelle = true }
                            .padding(vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(Icons.Rounded.Add, null)
                        Spacer(Modifier.width(12.dp))
                        Text(tr(R.string.new_playlist_ellipsis))
                    }
                }
                items(listes, key = { it.id }) { p ->
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .clickable {
                                Moteur.modifier {
                                    ajouter(p.id)
                                    Moteur.informer(tr(R.string.added_to_playlist, p.name))
                                }
                                onFermer()
                            }
                            .padding(vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Pochette(p.artKey, Modifier.size(40.dp))
                        Spacer(Modifier.width(12.dp))
                        Column {
                            Text(p.name, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            Text(
                                trn(R.plurals.n_tracks, p.trackCount.toInt()),
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }
            }
        },
    )
}

/** Saisie d'un nom (création ou renommage). `null` si annulé. */
@Composable
fun DialogueNom(titre: String, initial: String, valider: String, onResultat: (String?) -> Unit) {
    var texte by remember { mutableStateOf(initial) }
    AlertDialog(
        onDismissRequest = { onResultat(null) },
        title = { Text(titre) },
        text = {
            OutlinedTextField(
                value = texte,
                onValueChange = { texte = it },
                singleLine = true,
                label = { Text(tr(R.string.name)) },
            )
        },
        confirmButton = {
            TextButton(onClick = { onResultat(texte.trim()) }, enabled = texte.isNotBlank()) { Text(valider) }
        },
        dismissButton = { TextButton(onClick = { onResultat(null) }) { Text(tr(R.string.cancel)) } },
    )
}

/** Confirmation d'une action destructrice. */
@Composable
fun DialogueConfirmation(titre: String, texte: String, valider: String, onResultat: (Boolean) -> Unit) {
    AlertDialog(
        onDismissRequest = { onResultat(false) },
        title = { Text(titre) },
        text = { Text(texte) },
        confirmButton = { TextButton(onClick = { onResultat(true) }) { Text(valider) } },
        dismissButton = { TextButton(onClick = { onResultat(false) }) { Text(tr(R.string.cancel)) } },
    )
}

// ----------------------------------------------------------------------
// Menus des collections (album, artiste, genre, dossier, playlist)
// ----------------------------------------------------------------------

/** Collection visée par un menu d'appui long, avec de quoi l'afficher en tête du menu. */
data class CibleMenu(
    val ensemble: TrackSet,
    val titre: String,
    val sousTitre: String,
    val artKey: String?,
    val rond: Boolean = false,
)

/**
 * Menu d'appui long d'une collection : la lire, la lire en aléatoire, la
 * lire ensuite, l'ajouter à la file ou à une playlist. Les morceaux sont
 * résolus dans Rust (`TrackSet`), dans l'ordre de la collection.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun MenuCollection(c: CibleMenu, onFermer: () -> Unit, extra: (@Composable (fermer: () -> Unit) -> Unit)? = null) {
    var choixPlaylist by remember { mutableStateOf(false) }
    ModalBottomSheet(onDismissRequest = onFermer) {
        PleinEcranFenetre()
        Column(
            Modifier
                .navigationBarsPadding()
                .verticalScroll(rememberScrollState()),
        ) {
            EnteteMenu(c.artKey, c.titre, c.sousTitre, null, if (c.rond) CircleShape else MaterialTheme.shapes.small)
            HorizontalDivider(Modifier.padding(vertical = 8.dp))
            ActionMenu(Icons.Rounded.PlayArrow, tr(R.string.play)) {
                Moteur.commander { playCollection(c.ensemble, false) }
                onFermer()
            }
            ActionMenu(Icons.Rounded.Shuffle, tr(R.string.shuffle)) {
                Moteur.commander { playCollection(c.ensemble, true) }
                onFermer()
            }
            ActionMenu(Icons.AutoMirrored.Rounded.PlaylistPlay, tr(R.string.play_next)) {
                Moteur.commander {
                    enqueueCollection(c.ensemble, true)
                    Moteur.informer(tr(R.string.will_play_next, c.titre))
                }
                onFermer()
            }
            ActionMenu(Icons.AutoMirrored.Rounded.QueueMusic, tr(R.string.add_to_queue)) {
                Moteur.commander {
                    enqueueCollection(c.ensemble, false)
                    Moteur.informer(tr(R.string.added_to_queue, c.titre))
                }
                onFermer()
            }
            ActionMenu(Icons.AutoMirrored.Rounded.PlaylistAdd, tr(R.string.add_to_playlist_ellipsis)) { choixPlaylist = true }
            extra?.invoke(onFermer)
            Spacer(Modifier.height(12.dp))
        }
    }
    if (choixPlaylist) {
        val ensemble = c.ensemble
        ChoixPlaylist(
            exclure = (ensemble as? TrackSet.Playlist)?.id,
            ajouter = { id -> addToPlaylist(id, collectionTrackIds(ensemble)) },
        ) {
            choixPlaylist = false
            onFermer()
        }
    }
}

/** Menu d'appui long d'un album. */
@Composable
fun MenuAlbum(a: AlbumInfo, onFermer: () -> Unit) {
    val nav = LocalNav.current
    val sousTitre = listOf(a.artist, if (a.year > 0u) a.year.toString() else "").filter { it.isNotEmpty() }.joinToString(" · ")
    MenuCollection(CibleMenu(TrackSet.Album(a.key), a.title, sousTitre, a.artKey), onFermer) { fermer ->
        if (a.artist.isNotEmpty()) {
            ActionMenu(Icons.Rounded.Person, tr(R.string.go_to_artist)) {
                fermer()
                nav.navigate(Routes.artiste(a.artist))
            }
        }
    }
}

/** Menu d'appui long d'un artiste. */
@Composable
fun MenuArtiste(nom: String, artKey: String?, detail: String, onFermer: () -> Unit) {
    MenuCollection(CibleMenu(TrackSet.Artiste(nom), nom, detail, artKey, rond = true), onFermer)
}

/** Menu d'appui long d'un genre. */
@Composable
fun MenuGenre(nom: String, artKey: String?, detail: String, onFermer: () -> Unit) {
    MenuCollection(CibleMenu(TrackSet.Genre(nom), nom, detail, artKey), onFermer)
}

/** Menu d'appui long d'un dossier (avec ses sous-dossiers). */
@Composable
fun MenuDossier(chemin: String, nom: String, artKey: String?, detail: String, onFermer: () -> Unit) {
    MenuCollection(CibleMenu(TrackSet.Dossier(chemin), nom, detail, artKey), onFermer)
}

/** Menu d'appui long d'une playlist intelligente. */
@Composable
fun MenuIntelligente(type: SmartPlaylist, titre: String, onFermer: () -> Unit) {
    MenuCollection(CibleMenu(TrackSet.Intelligente(type), titre, tr(R.string.smart_playlist), null), onFermer)
}

/** Menu d'appui long d'une playlist : lecture, plus renommer, exporter et supprimer. */
@Composable
fun MenuPlaylist(p: PlaylistInfo, gestion: GestionPlaylists, onFermer: () -> Unit) {
    val detail = "${trn(R.plurals.n_tracks, p.trackCount.toInt())} · ${formatDureeLongue(p.durationMs)}"
    MenuCollection(CibleMenu(TrackSet.Playlist(p.id), p.name, detail, p.artKey), onFermer) { fermer ->
        ActionMenu(Icons.Rounded.Edit, tr(R.string.rename)) {
            fermer()
            gestion.renommer(p)
        }
        ActionMenu(Icons.Rounded.FileUpload, tr(R.string.export_m3u8)) {
            fermer()
            gestion.exporter(p)
        }
        ActionMenu(Icons.Rounded.Delete, tr(R.string.delete)) {
            fermer()
            gestion.supprimer(p)
        }
    }
}

/**
 * Renommer, exporter et supprimer une playlist. Les dialogues et le
 * sélecteur de fichier vivent dans l'écran ([DialoguesPlaylists]), pas dans
 * le menu : ils doivent survivre à sa fermeture.
 */
@Stable
class GestionPlaylists internal constructor() {
    internal var aRenommer by mutableStateOf<PlaylistInfo?>(null)
    internal var aSupprimer by mutableStateOf<PlaylistInfo?>(null)
    internal var lancerExport: (PlaylistInfo) -> Unit = {}

    fun renommer(p: PlaylistInfo) {
        aRenommer = p
    }

    fun supprimer(p: PlaylistInfo) {
        aSupprimer = p
    }

    fun exporter(p: PlaylistInfo) {
        lancerExport(p)
    }
}

@Composable
fun rememberGestionPlaylists(): GestionPlaylists {
    val ctx = LocalContext.current
    val gestion = remember { GestionPlaylists() }
    // Playlist en cours d'export : survit à une rotation pendant le choix de
    // l'emplacement, sans quoi le fichier créé resterait vide.
    var id by rememberSaveable { mutableStateOf<Long?>(null) }
    var nom by rememberSaveable { mutableStateOf("") }
    val exporteur = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("audio/x-mpegurl")) { uri ->
        val playlist = id
        val titre = nom
        id = null
        if (uri == null || playlist == null) return@rememberLauncherForActivityResult
        Moteur.lancer {
            val tmp = File(ctx.cacheDir, "export-$playlist.m3u8")
            exportPlaylist(playlist, tmp.absolutePath)
            ctx.contentResolver.openOutputStream(uri)?.use { out -> tmp.inputStream().use { it.copyTo(out) } }
            tmp.delete()
            Moteur.informer(tr(R.string.playlist_exported, titre))
        }
    }
    SideEffect {
        gestion.lancerExport = { p ->
            id = p.id
            nom = p.name
            exporteur.launch("${p.name}.m3u8")
        }
    }
    return gestion
}

/** Dialogues de renommage et de suppression ; `onSupprimee` après confirmation. */
@Composable
fun DialoguesPlaylists(gestion: GestionPlaylists, onSupprimee: (Long) -> Unit = {}) {
    gestion.aRenommer?.let { p ->
        DialogueNom(tr(R.string.rename_playlist), p.name, tr(R.string.rename)) { nom ->
            gestion.aRenommer = null
            if (nom != null) Moteur.modifier { renamePlaylist(p.id, nom) }
        }
    }
    gestion.aSupprimer?.let { p ->
        DialogueConfirmation(
            tr(R.string.delete_playlist_q),
            tr(R.string.delete_playlist_text, p.name),
            tr(R.string.delete),
        ) { ok ->
            gestion.aSupprimer = null
            if (ok) {
                Moteur.modifier { deletePlaylist(p.id) }
                onSupprimee(p.id)
            }
        }
    }
}

/** Puce (genre, dossier, playlist intelligente) : toucher pour ouvrir, appui long pour le menu. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun PuceAppuiLong(
    texte: String,
    onToucher: () -> Unit,
    onAppuiLong: () -> Unit,
    modifier: Modifier = Modifier,
    icone: ImageVector? = null,
) {
    val haptique = LocalHapticFeedback.current
    Surface(
        modifier = modifier,
        shape = MaterialTheme.shapes.small,
        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
        color = MaterialTheme.colorScheme.surface,
    ) {
        Row(
            Modifier
                .combinedClickable(
                    role = Role.Button,
                    onLongClickLabel = tr(R.string.more_options),
                    onLongClick = appuiLong(haptique, onAppuiLong),
                    onClick = onToucher,
                )
                .heightIn(min = 32.dp)
                .padding(horizontal = 12.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (icone != null) {
                Icon(icone, null, Modifier.size(18.dp))
                Spacer(Modifier.width(8.dp))
            }
            Text(texte, style = MaterialTheme.typography.labelLarge)
        }
    }
}
