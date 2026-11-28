package fr.audiophile.lecteur.ui.ecrans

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
import fr.audiophile.lecteur.ui.components.pluriel
import fr.audiophile.lecteur.ui.components.poigneeReorganisation
import fr.audiophile.lecteur.ui.components.rememberEtatReorganisation
import fr.audiophile.lecteur.ui.components.rememberGestionPlaylists
import fr.audiophile.lecteur.ui.Domaines
import fr.audiophile.lecteur.ui.donnees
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
    val listes = donnees(emptyList<PlaylistInfo>(), Domaines.PLAYLISTS) { playlists() }
    val gestion = rememberGestionPlaylists()
    var creer by remember { mutableStateOf(false) }
    var menu by remember { mutableStateOf<PlaylistInfo?>(null) }
    var menuIntelligente by remember { mutableStateOf<SmartPlaylist?>(null) }

    val importer = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        uri ?: return@rememberLauncherForActivityResult
        val nomFichier = uri.lastPathSegment?.substringAfterLast('/') ?: "liste.m3u8"
        val f = copierVersCache(ctx, uri, "import-" + nomFichier.replace(Regex("[^A-Za-z0-9._-]"), "_"))
        if (f == null) {
            Moteur.signalerErreur("Impossible de lire cette playlist.")
        } else {
            val nom = nomFichier.substringBeforeLast('.')
            Moteur.lancer {
                importPlaylist(f.absolutePath, nom)
                f.delete()
            }
        }
    }

    Box(Modifier.fillMaxSize()) {
        LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 96.dp)) {
            item { TitreSection("Playlists intelligentes") }
            items(TITRES_INTELLIGENTS.entries.toList()) { (type, titre) ->
                Row(
                    Modifier
                        .fillMaxWidth()
                        .combinedClickable(
                            onClickLabel = "Ouvrir la playlist",
                            onLongClickLabel = "Plus d'options",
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
                TitreSection("Mes playlists") {
                    IconButton(onClick = {
                        importer.launch(arrayOf("audio/x-mpegurl", "audio/mpegurl", "application/vnd.apple.mpegurl", "application/x-mpegurl", "*/*"))
                    }) { Icon(Icons.Rounded.FileDownload, "Importer une playlist M3U") }
                }
            }
            if (listes.isEmpty()) {
                item {
                    Text(
                        "Aucune playlist. Créez-en une ou importez un fichier .m3u / .m3u8.",
                        Modifier.padding(horizontal = MargeEcran),
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            items(listes, key = { it.id }) { p ->
                Row(
                    Modifier
                        .fillMaxWidth()
                        .combinedClickable(
                            onClickLabel = "Ouvrir la playlist",
                            onLongClickLabel = "Plus d'options",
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
                            "${pluriel(p.trackCount.toInt(), "morceau", "morceaux")} · ${formatDureeLongue(p.durationMs)}",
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
            text = { Text("Nouvelle playlist") },
            modifier = Modifier
                .align(Alignment.BottomEnd)
                .padding(16.dp),
        )
    }
    if (creer) {
        DialogueNom("Nouvelle playlist", "", "Créer") { nom ->
            creer = false
            if (nom != null) Moteur.lancer { createPlaylist(nom) }
        }
    }
    menu?.let { p -> MenuPlaylist(p, gestion) { menu = null } }
    menuIntelligente?.let { type -> MenuIntelligente(type, TITRES_INTELLIGENTS[type] ?: "") { menuIntelligente = null } }
    DialoguesPlaylists(gestion)
}

@Composable
fun EcranPlaylist(id: Long) {
    val nav = LocalNav.current
    val listes = donnees(emptyList<PlaylistInfo>(), Domaines.PLAYLISTS) { playlists() }
    val info = listes.firstOrNull { it.id == id }
    val morceaux = donnees(emptyList<TrackInfo>(), Domaines.PLAYLISTS, id) { playlistTracks(id) }
    val gestion = rememberGestionPlaylists()
    var menu by remember { mutableStateOf(false) }
    var edition by remember { mutableStateOf(false) }

    Column(Modifier.fillMaxSize()) {
        BarreRetour(info?.name ?: "Playlist") {
            if (morceaux.size > 1 || edition) {
                IconButton(onClick = { edition = !edition }) {
                    Icon(if (edition) Icons.Rounded.Done else Icons.Rounded.SwapVert, if (edition) "Terminer" else "Réorganiser")
                }
            }
            if (info != null) {
                IconButton(onClick = { menu = true }) { Icon(Icons.Rounded.MoreVert, "Plus d'options") }
            }
        }
        if (edition) {
            EditionPlaylist(id, morceaux)
        } else if (morceaux.isEmpty()) {
            fr.audiophile.lecteur.ui.components.EtatVide(
                Icons.AutoMirrored.Rounded.QueueMusic,
                "Playlist vide",
                "Ajoutez des morceaux depuis leur menu « Ajouter à une playlist… » (appui long sur un morceau ou un album).",
            )
        } else {
            ListeMorceaux(
                morceaux,
                ListContext.COLLECTION,
                entete = {
                    item {
                        Text(
                            "${pluriel(morceaux.size, "morceau", "morceaux")} · ${formatDureeLongue(morceaux.sumOf { it.durationMs })}",
                            Modifier.padding(horizontal = MargeEcran, vertical = 4.dp),
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    item { BoutonsLecture(morceaux) }
                },
                menuExtra = { _, index, fermer ->
                    ActionMenu(Icons.Rounded.RemoveCircleOutline, "Retirer de cette playlist") {
                        Moteur.lancer { removeFromPlaylist(id, index.toUInt()) }
                        fermer()
                    }
                },
            )
        }
    }
    if (menu && info != null) MenuPlaylist(info, gestion) { menu = false }
    DialoguesPlaylists(gestion) { nav.popBackStack() }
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
        Moteur.lancer { moveInPlaylist(id, de.toUInt(), vers.toUInt()) }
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
                                add(CustomAccessibilityAction("Monter") {
                                    Moteur.lancer { moveInPlaylist(id, src.toUInt(), (src - 1).toUInt()) }
                                    true
                                })
                            }
                            if (src < morceaux.lastIndex) {
                                add(CustomAccessibilityAction("Descendre") {
                                    Moteur.lancer { moveInPlaylist(id, src.toUInt(), (src + 1).toUInt()) }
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
                IconButton(onClick = { Moteur.lancer { removeFromPlaylist(id, src.toUInt()) } }) {
                    Icon(Icons.Rounded.RemoveCircleOutline, "Retirer de la playlist")
                }
                Box(
                    Modifier
                        .size(48.dp)
                        .poigneeReorganisation(reorg, i),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(Icons.Rounded.DragHandle, "Glisser pour déplacer", tint = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }
    }
}
