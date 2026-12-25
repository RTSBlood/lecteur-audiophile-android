package fr.audiophile.lecteur.ui.ecrans

import fr.audiophile.lecteur.tr
import fr.audiophile.lecteur.R
import fr.audiophile.lecteur.trn
import android.content.Context
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.QueueMusic
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.AutoAwesome
import androidx.compose.material.icons.rounded.Done
import androidx.compose.material.icons.rounded.DragHandle
import androidx.compose.material.icons.rounded.FileDownload
import androidx.compose.material.icons.rounded.MoreVert
import androidx.compose.material.icons.rounded.RemoveCircleOutline
import androidx.compose.material.icons.rounded.SwapVert
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import fr.audiophile.lecteur.core.ListContext
import fr.audiophile.lecteur.core.PlaylistInfo
import fr.audiophile.lecteur.core.SmartPlaylist
import fr.audiophile.lecteur.core.TrackInfo
import fr.audiophile.lecteur.engine.Moteur
import fr.audiophile.lecteur.ui.components.ActionMenu
import fr.audiophile.lecteur.ui.components.Chargement
import fr.audiophile.lecteur.ui.components.DialogueNom
import fr.audiophile.lecteur.ui.components.DialoguesPlaylists
import fr.audiophile.lecteur.ui.components.LocalNav
import fr.audiophile.lecteur.ui.components.MaintienGeste
import fr.audiophile.lecteur.ui.components.MargeEcran
import fr.audiophile.lecteur.ui.components.MenuIntelligente
import fr.audiophile.lecteur.ui.components.MenuPlaylist
import fr.audiophile.lecteur.ui.components.Pochette
import fr.audiophile.lecteur.ui.components.Routes
import fr.audiophile.lecteur.ui.components.TitreSection
import fr.audiophile.lecteur.ui.components.appuiLong
import fr.audiophile.lecteur.ui.components.emplacementReorganisable
import fr.audiophile.lecteur.ui.components.formatDureeLongue
import fr.audiophile.lecteur.ui.components.poigneeReorganisation
import fr.audiophile.lecteur.ui.components.rememberEtatReorganisation
import fr.audiophile.lecteur.ui.components.rememberGestionPlaylists
import fr.audiophile.lecteur.ui.components.rememberRetour
import fr.audiophile.lecteur.ui.Domaines
import fr.audiophile.lecteur.ui.donnees
import fr.audiophile.lecteur.ui.nomDuDocument
import java.io.File

/** Copie un document choisi via le sélecteur système dans le cache. */
private fun copierVersCache(ctx: Context, uri: Uri, nom: String): File? = try {
    val f = File(ctx.cacheDir, nom)
    ctx.contentResolver.openInputStream(uri)?.use { input -> f.outputStream().use { input.copyTo(it) } }
    f
} catch (e: Exception) {
    null
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
fun OngletPlaylists() {
    val nav = LocalNav.current
    val ctx = LocalContext.current
    val haptique = LocalHapticFeedback.current
    val chargees = donnees("playlists", emptyList<PlaylistInfo>(), Domaines.PLAYLISTS) { playlists() }
    val listes = chargees.orEmpty()
    val gestion = rememberGestionPlaylists()
    var creer by remember { mutableStateOf(false) }
    var menu by remember { mutableStateOf<PlaylistInfo?>(null) }
    var menuIntelligente by remember { mutableStateOf<SmartPlaylist?>(null) }

    val importer = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        uri ?: return@rememberLauncherForActivityResult
        Moteur.lancer {
            // Le vrai nom du fichier : son adresse peut n'être qu'un numéro.
            val nom = nomDuDocument(ctx, uri)?.substringBeforeLast('.')?.takeIf { it.isNotBlank() }
            val f = copierVersCache(ctx, uri, "import-playlist.m3u8")
            if (f == null) {
                Moteur.signalerErreur(tr(R.string.cannot_read_playlist))
                return@lancer
            }
            try {
                val r = importPlaylist(f.absolutePath, nom)
                val trouves = r.found.toInt()
                val total = r.total.toInt()
                Moteur.informer(
                    if (r.id == null) tr(R.string.import_none)
                    else tr(R.string.import_result, r.name, trouves, trn(R.plurals.n_tracks, total)),
                )
            } finally {
                f.delete()
            }
        }
    }

    Box(Modifier.fillMaxSize()) {
        LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 96.dp)) {
            item { TitreSection(tr(R.string.smart_playlists)) }
            items(TITRES_INTELLIGENTS.entries.toList()) { (type, titre) ->
                Row(
                    Modifier
                        .fillMaxWidth()
                        .combinedClickable(
                            onClickLabel = tr(R.string.open_playlist),
                            onLongClickLabel = tr(R.string.more_options),
                            onLongClick = appuiLong(haptique) { menuIntelligente = type },
                            onClick = { nav.navigate(Routes.intelligente(type.name)) },
                        )
                        .padding(horizontal = MargeEcran, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(Icons.Rounded.AutoAwesome, null, Modifier.size(40.dp), tint = MaterialTheme.colorScheme.secondary)
                    Spacer(Modifier.width(14.dp))
                    Text(titre, style = MaterialTheme.typography.titleMedium)
                }
            }
            item {
                TitreSection(tr(R.string.my_playlists)) {
                    IconButton(onClick = {
                        importer.launch(arrayOf("audio/x-mpegurl", "audio/mpegurl", "application/vnd.apple.mpegurl", "application/x-mpegurl", "*/*"))
                    }) { Icon(Icons.Rounded.FileDownload, tr(R.string.import_m3u)) }
                }
            }
            if (chargees?.isEmpty() == true) {
                item {
                    Text(
                        tr(R.string.no_playlists),
                        // Place laissée au bouton « Nouvelle playlist », qui le recouvrait.
                        Modifier.padding(start = MargeEcran, end = 200.dp),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            items(listes, key = { it.id }) { p ->
                Row(
                    Modifier
                        .fillMaxWidth()
                        .combinedClickable(
                            onClickLabel = tr(R.string.open_playlist),
                            onLongClickLabel = tr(R.string.more_options),
                            onLongClick = appuiLong(haptique) { menu = p },
                            onClick = { nav.navigate(Routes.playlist(p.id)) },
                        )
                        .padding(horizontal = MargeEcran, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Pochette(p.artKey, Modifier.size(56.dp))
                    Spacer(Modifier.width(14.dp))
                    Column(Modifier.weight(1f)) {
                        Text(p.name, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        Text(
                            "${trn(R.plurals.n_tracks, p.trackCount.toInt())} · ${formatDureeLongue(p.durationMs)}",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
        }
        ExtendedFloatingActionButton(
            onClick = { creer = true },
            icon = { Icon(Icons.Rounded.Add, null) },
            text = { Text(tr(R.string.new_playlist)) },
            modifier = Modifier
                .align(Alignment.BottomEnd)
                .padding(16.dp),
        )
    }
    if (creer) {
        DialogueNom(tr(R.string.new_playlist), "", tr(R.string.create)) { nom ->
            creer = false
            if (nom != null) Moteur.modifier { createPlaylist(nom) }
        }
    }
    menu?.let { p -> MenuPlaylist(p, gestion) { menu = null } }
    menuIntelligente?.let { type -> MenuIntelligente(type, TITRES_INTELLIGENTS[type] ?: "") { menuIntelligente = null } }
    DialoguesPlaylists(gestion)
}

@Composable
fun EcranPlaylist(id: Long) {
    val retour = rememberRetour()
    val listes = donnees("playlists", emptyList<PlaylistInfo>(), Domaines.PLAYLISTS) { playlists() }
    val info = listes?.firstOrNull { it.id == id }
    val charges = donnees("playlist.titres", emptyList<TrackInfo>(), Domaines.PLAYLISTS, id) { playlistTracks(id) }
    val morceaux = charges.orEmpty()
    val gestion = rememberGestionPlaylists()
    var menu by remember { mutableStateOf(false) }
    var edition by remember { mutableStateOf(false) }

    Column(Modifier.fillMaxSize()) {
        BarreRetour(info?.name ?: tr(R.string.playlist)) {
            if (morceaux.size > 1 || edition) {
                IconButton(onClick = { edition = !edition }) {
                    Icon(if (edition) Icons.Rounded.Done else Icons.Rounded.SwapVert, if (edition) tr(R.string.done) else tr(R.string.reorder))
                }
            }
            if (info != null) {
                IconButton(onClick = { menu = true }) { Icon(Icons.Rounded.MoreVert, tr(R.string.more_options)) }
            }
        }
        if (charges == null) {
            Chargement()
        } else if (edition) {
            EditionPlaylist(id, morceaux)
        } else if (morceaux.isEmpty()) {
            fr.audiophile.lecteur.ui.components.EtatVide(
                Icons.AutoMirrored.Rounded.QueueMusic,
                tr(R.string.empty_playlist),
                tr(R.string.empty_playlist_text),
            )
        } else {
            ListeMorceaux(
                morceaux,
                ListContext.COLLECTION,
                entete = {
                    item {
                        Text(
                            "${trn(R.plurals.n_tracks, morceaux.size)} · ${formatDureeLongue(morceaux.sumOf { it.durationMs })}",
                            Modifier.padding(horizontal = MargeEcran, vertical = 4.dp),
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    item { BoutonsLecture(morceaux) }
                },
                menuExtra = { t, index, fermer ->
                    ActionMenu(Icons.Rounded.RemoveCircleOutline, tr(R.string.remove_from_this_playlist)) {
                        Moteur.modifier { removeFromPlaylist(id, index.toUInt(), t.id) }
                        fermer()
                    }
                },
            )
        }
    }
    if (menu && info != null) MenuPlaylist(info, gestion) { menu = false }
    DialoguesPlaylists(gestion) { retour() }
}

/**
 * Réorganisation d'une playlist : glisser un morceau par sa poignée pour le
 * déplacer (la liste défile d'elle-même près des bords), ou le retirer.
 * TalkBack propose « Monter », « Descendre » et « Retirer » sur chaque ligne.
 */
@Composable
private fun EditionPlaylist(id: Long, morceaux: List<TrackInfo>) {
    val liste = rememberLazyListState()
    val reorg = rememberEtatReorganisation(liste, morceaux.size, morceaux) { de, vers ->
        Moteur.modifier { moveInPlaylist(id, de.toUInt(), vers.toUInt()) }
    }
    LazyColumn(state = liste, modifier = Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 24.dp)) {
        items(morceaux.size, contentType = { "edition" }) { i ->
            MaintienGeste(reorg, i)
            val src = reorg.source(i)
            val t = morceaux.getOrNull(src) ?: return@items
            val saisi = reorg.estSaisi(i)
            Row(
                Modifier
                    .emplacementReorganisable(reorg, i)
                    .shadow(if (saisi) 8.dp else 0.dp)
                    .background(if (saisi) MaterialTheme.colorScheme.surfaceContainerHighest else Color.Transparent)
                    .fillMaxWidth()
                    .heightIn(min = 60.dp)
                    .semantics {
                        customActions = buildList {
                            if (src > 0) {
                                add(CustomAccessibilityAction(tr(R.string.move_up)) {
                                    Moteur.modifier { moveInPlaylist(id, src.toUInt(), (src - 1).toUInt()) }
                                    true
                                })
                            }
                            if (src < morceaux.lastIndex) {
                                add(CustomAccessibilityAction(tr(R.string.move_down)) {
                                    Moteur.modifier { moveInPlaylist(id, src.toUInt(), (src + 1).toUInt()) }
                                    true
                                })
                            }
                        }
                    }
                    .padding(start = MargeEcran, top = 4.dp, bottom = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Pochette(t.artKey, Modifier.size(40.dp))
                Spacer(Modifier.width(12.dp))
                Column(Modifier.weight(1f)) {
                    Text(t.title, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(
                        t.artist,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                IconButton(onClick = { Moteur.modifier { removeFromPlaylist(id, src.toUInt(), t.id) } }) {
                    Icon(Icons.Rounded.RemoveCircleOutline, tr(R.string.remove_from_playlist))
                }
                Box(
                    Modifier
                        .size(48.dp)
                        .poigneeReorganisation(reorg, i),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(Icons.Rounded.DragHandle, tr(R.string.drag_to_move), tint = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }
    }
}
