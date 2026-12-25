package fr.audiophile.lecteur.playback

import android.content.Context
import android.os.Bundle
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.LibraryResult
import androidx.media3.session.MediaConstants
import androidx.media3.session.MediaLibraryService.LibraryParams
import androidx.media3.session.MediaLibraryService.MediaLibrarySession
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSession.ConnectionResult
import androidx.media3.session.MediaSession.ControllerInfo
import androidx.media3.session.MediaSession.MediaItemsWithStartPosition
import com.google.common.collect.ImmutableList
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import com.google.common.util.concurrent.SettableFuture
import fr.audiophile.lecteur.R
import fr.audiophile.lecteur.core.AlbumSort
import fr.audiophile.lecteur.core.ArtSize
import fr.audiophile.lecteur.core.ListContext
import fr.audiophile.lecteur.core.MusicEngine
import fr.audiophile.lecteur.core.SmartPlaylist
import fr.audiophile.lecteur.core.TrackInfo
import fr.audiophile.lecteur.core.TrackSort
import fr.audiophile.lecteur.engine.Moteur
import fr.audiophile.lecteur.tr
import fr.audiophile.lecteur.trn
import fr.audiophile.lecteur.ui.ecrans.TITRES_INTELLIGENTS
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch

/**
 * Bibliothèque vue de l'extérieur : Android Auto la parcourt et y cherche,
 * Android y trouve de quoi reprendre la lecture quand l'application a été
 * fermée (bouton du casque, réglages rapides).
 *
 * Un élément se désigne par `type/argument` (dossier) ou `dossier#morceau`
 * (morceau lu dans ce dossier, avec la suite) ; `dossier#~` : tout le dossier,
 * en aléatoire ; `demande/texte` : demande vocale, résolue par Rust.
 * L'identifiant suffit à [jouer] pour lancer la lecture.
 */
@UnstableApi
class Catalogue(private val ctx: Context, private val scope: CoroutineScope) : MediaLibrarySession.Callback {

    companion object {
        /** Session enregistrée, à reprendre où elle en était. */
        const val REPRISE = "reprise"

        private const val RACINE = "racine"
        private const val PLAYLISTS = "playlists"
        private const val FAVORIS = "favoris"
        private const val RECENTS = "recents"
        private const val ALBUMS = "albums"
        private const val ARTISTES = "artistes"
        private const val TITRES = "titres"
        private const val ALBUM = "album"
        private const val ARTISTE = "artiste"
        private const val PLAYLIST = "playlist"
        private const val INTELLIGENTE = "intelligente"
        private const val RECHERCHE = "recherche"
        private const val DEMANDE = "demande"
        private const val ALEATOIRE = "~"
        private const val RECHERCHE_MAX = 60u
        private const val RECENTS_MAX = 60u

        /** Applications du système et de Google qui affichent la bibliothèque. */
        private val LECTEURS_CONNUS = setOf(
            "com.google.android.projection.gearhead", // Android Auto
            "com.google.android.googlequicksearchbox",
            "com.google.android.carassistant",
            "com.android.systemui",
            "com.android.bluetooth",
        )

        /** Morceaux du dossier `id`, dans l'ordre de lecture. */
        private fun MusicEngine.morceaux(id: String): List<TrackInfo> {
            val argument = id.substringAfter('/', "")
            return when (id.substringBefore('/')) {
                FAVORIS -> favorites()
                RECENTS -> recentlyPlayed(RECENTS_MAX)
                TITRES -> tracks(TrackSort.TITRE)
                ALBUM -> albumTracks(argument)
                ARTISTE -> artistDetail(argument).tracks
                PLAYLIST -> argument.toLongOrNull()?.let { playlistTracks(it) }.orEmpty()
                INTELLIGENTE -> SmartPlaylist.entries.firstOrNull { it.name == argument }?.let { smartPlaylist(it) }.orEmpty()
                RECHERCHE -> search(argument, RECHERCHE_MAX).tracks
                else -> emptyList()
            }
        }

        /** Lance l'élément choisi depuis une application externe. */
        fun MusicEngine.jouer(id: String) {
            if (id.startsWith("$DEMANDE/")) return playRequest(id.substringAfter('/'))
            val ids = morceaux(id.substringBeforeLast('#')).map { it.id }
            if (ids.isEmpty()) return
            val choix = id.substringAfterLast('#')
            if (choix == ALEATOIRE) {
                playTracks(ids, ids.indices.random().toUInt(), true)
            } else {
                val rang = choix.toLongOrNull()?.let { ids.indexOf(it) }?.coerceAtLeast(0) ?: 0
                playFromList(ids, rang.toUInt(), ListContext.COLLECTION)
            }
        }
    }

    /** Réponse calculée hors du fil d'affichage, une fois le moteur prêt. */
    private fun <T> futur(calcul: suspend MusicEngine.() -> T): ListenableFuture<T> {
        val f = SettableFuture.create<T>()
        val tache = scope.launch(Dispatchers.IO) {
            try {
                f.set(Moteur.attendre().calcul())
            } catch (e: CancellationException) {
                f.cancel(false)
                throw e
            } catch (e: Exception) {
                f.setException(e)
            }
        }
        // Service arrêté avant la réponse : ne pas laisser Media3 l'attendre.
        tache.invokeOnCompletion { if (!f.isDone) f.cancel(false) }
        return f
    }

    // ------------------------------------------------------------------
    // Accès
    // ------------------------------------------------------------------

    /**
     * Toute application peut commander la lecture (montre, voiture, casque) ;
     * seules les applications de confiance peuvent lire la bibliothèque.
     */
    override fun onConnect(session: MediaSession, controller: ControllerInfo): ConnectionResult {
        val confiance = controller.isTrusted ||
            controller.packageName == ctx.packageName ||
            controller.packageName in LECTEURS_CONNUS
        return ConnectionResult.AcceptedResultBuilder(session)
            .setAvailableSessionCommands(
                if (confiance) ConnectionResult.DEFAULT_SESSION_AND_LIBRARY_COMMANDS
                else ConnectionResult.DEFAULT_SESSION_COMMANDS
            )
            .build()
    }

    // ------------------------------------------------------------------
    // Parcours
    // ------------------------------------------------------------------

    private fun dossier(
        id: String,
        titre: String,
        sousTitre: String? = null,
        artKey: String? = null,
        type: Int = MediaMetadata.MEDIA_TYPE_FOLDER_MIXED,
        grille: Boolean = false,
    ): MediaItem = MediaItem.Builder()
        .setMediaId(id)
        .setMediaMetadata(
            MediaMetadata.Builder()
                .setTitle(titre)
                .setSubtitle(sousTitre)
                .setArtworkUri(artKey?.let { FournisseurPochettes.uri(ctx, it) })
                .setIsBrowsable(true)
                .setIsPlayable(false)
                .setMediaType(type)
                .setExtras(if (grille) GRILLE else null)
                .build()
        )
        .build()

    private fun morceau(parent: String, t: TrackInfo): MediaItem = MediaItem.Builder()
        .setMediaId("$parent#${t.id}")
        .setMediaMetadata(
            MediaMetadata.Builder()
                .setTitle(t.title)
                .setArtist(t.artist.ifEmpty { tr(R.string.unknown_artist) })
                .setAlbumTitle(t.album)
                .setArtworkUri(FournisseurPochettes.uri(ctx, t.artKey))
                .setIsBrowsable(false)
                .setIsPlayable(true)
                .setMediaType(MediaMetadata.MEDIA_TYPE_MUSIC)
                .build()
        )
        .build()

    private fun aleatoire(parent: String): MediaItem = MediaItem.Builder()
        .setMediaId("$parent#$ALEATOIRE")
        .setMediaMetadata(
            MediaMetadata.Builder()
                .setTitle(tr(R.string.shuffle))
                .setIsBrowsable(false)
                .setIsPlayable(true)
                .setMediaType(MediaMetadata.MEDIA_TYPE_PLAYLIST)
                .build()
        )
        .build()

    private fun MusicEngine.enfants(id: String): List<MediaItem> = when (id) {
        // Android Auto n'affiche que quatre onglets : le reste vient après.
        RACINE -> listOf(
            dossier(PLAYLISTS, tr(R.string.tab_playlists), type = MediaMetadata.MEDIA_TYPE_FOLDER_PLAYLISTS),
            dossier(FAVORIS, tr(R.string.tab_favorites)),
            dossier(ALBUMS, tr(R.string.albums), type = MediaMetadata.MEDIA_TYPE_FOLDER_ALBUMS, grille = true),
            dossier(ARTISTES, tr(R.string.artists), type = MediaMetadata.MEDIA_TYPE_FOLDER_ARTISTS),
            dossier(RECENTS, tr(R.string.recently_played)),
        )
        PLAYLISTS -> playlists().map { p ->
            dossier(
                "$PLAYLIST/${p.id}",
                p.name,
                trn(R.plurals.n_tracks, p.trackCount.toInt()),
                p.artKey,
                MediaMetadata.MEDIA_TYPE_PLAYLIST,
            )
        } + TITRES_INTELLIGENTS.map { (type, titre) ->
            dossier("$INTELLIGENTE/${type.name}", titre, type = MediaMetadata.MEDIA_TYPE_PLAYLIST)
        }
        ALBUMS -> albums(AlbumSort.ARTISTE).map { a ->
            dossier("$ALBUM/${a.key}", a.title, a.artist, a.artKey, MediaMetadata.MEDIA_TYPE_ALBUM)
        }
        ARTISTES -> artists().map { a ->
            dossier(
                "$ARTISTE/${a.name}",
                a.name,
                trn(R.plurals.n_tracks, a.trackCount.toInt()),
                a.artKey,
                MediaMetadata.MEDIA_TYPE_ARTIST,
            )
        }
        else -> {
            val liste = morceaux(id)
            val melange = if (liste.size > 1) listOf(aleatoire(id)) else emptyList()
            melange + liste.map { morceau(id, it) }
        }
    }

    private fun page(liste: List<MediaItem>, page: Int, taille: Int): ImmutableList<MediaItem> {
        val debut = (page.toLong() * taille).coerceIn(0, liste.size.toLong()).toInt()
        val fin = (debut.toLong() + taille).coerceIn(debut.toLong(), liste.size.toLong()).toInt()
        return ImmutableList.copyOf(liste.subList(debut, fin))
    }

    override fun onGetLibraryRoot(
        session: MediaLibrarySession,
        browser: ControllerInfo,
        params: LibraryParams?,
    ): ListenableFuture<LibraryResult<MediaItem>> =
        futur { LibraryResult.ofItem(dossier(RACINE, tr(R.string.app_name)), params) }

    override fun onGetChildren(
        session: MediaLibrarySession,
        browser: ControllerInfo,
        parentId: String,
        page: Int,
        pageSize: Int,
        params: LibraryParams?,
    ): ListenableFuture<LibraryResult<ImmutableList<MediaItem>>> =
        futur { LibraryResult.ofItemList(page(enfants(parentId), page, pageSize), params) }

    override fun onGetItem(
        session: MediaLibrarySession,
        browser: ControllerInfo,
        mediaId: String,
    ): ListenableFuture<LibraryResult<MediaItem>> = futur {
        // Un dossier : Media3 vérifie seulement qu'il s'ouvre.
        val parent = mediaId.substringBeforeLast('#')
        val trouve = if (parent == mediaId) null else morceaux(parent).firstOrNull { "$parent#${it.id}" == mediaId }
        val element = trouve?.let { morceau(parent, it) }
            ?: enfants(RACINE).firstOrNull { it.mediaId == mediaId }
            ?: dossier(mediaId, mediaId.substringAfter('/'))
        LibraryResult.ofItem(element, null)
    }

    override fun onSearch(
        session: MediaLibrarySession,
        browser: ControllerInfo,
        query: String,
        params: LibraryParams?,
    ): ListenableFuture<LibraryResult<Void>> = futur {
        val n = search(query, RECHERCHE_MAX).tracks.size
        scope.launch(Dispatchers.Main) { session.notifySearchResultChanged(browser, query, n, params) }
        LibraryResult.ofVoid(params)
    }

    override fun onGetSearchResult(
        session: MediaLibrarySession,
        browser: ControllerInfo,
        query: String,
        page: Int,
        pageSize: Int,
        params: LibraryParams?,
    ): ListenableFuture<LibraryResult<ImmutableList<MediaItem>>> = futur {
        val parent = "$RECHERCHE/$query"
        LibraryResult.ofItemList(page(morceaux(parent).map { morceau(parent, it) }, page, pageSize), params)
    }

    // ------------------------------------------------------------------
    // Lecture
    // ------------------------------------------------------------------

    /** Élément choisi, ou demande vocale : l'identifiant est transmis à [RustPlayer]. */
    override fun onSetMediaItems(
        mediaSession: MediaSession,
        controller: ControllerInfo,
        mediaItems: List<MediaItem>,
        startIndex: Int,
        startPositionMs: Long,
    ): ListenableFuture<MediaItemsWithStartPosition> {
        val choisi = mediaItems.getOrNull(startIndex.coerceAtLeast(0)) ?: mediaItems.firstOrNull()
        val demande = choisi?.requestMetadata?.searchQuery
        val element = when {
            choisi == null -> null
            choisi.mediaId.isEmpty() && demande != null -> choisi.buildUpon().setMediaId("$DEMANDE/$demande").build()
            else -> choisi
        }
        return Futures.immediateFuture(MediaItemsWithStartPosition(listOfNotNull(element), C.INDEX_UNSET, C.TIME_UNSET))
    }

    /**
     * Bouton du casque ou carte des réglages rapides, application fermée : la
     * file et la position viennent de la session enregistrée, que le moteur
     * restaure lui-même. Media3 n'a besoin que de savoir quoi afficher.
     */
    override fun onPlaybackResumption(
        mediaSession: MediaSession,
        controller: ControllerInfo,
    ): ListenableFuture<MediaItemsWithStartPosition> = futur {
        Moteur.attendreSession()
        val s = snapshot()
        val t = s.current ?: error("aucune session à reprendre")
        val meta = MediaMetadata.Builder()
            .setTitle(t.title)
            .setArtist(t.artist.ifEmpty { tr(R.string.unknown_artist) })
            .setAlbumTitle(t.album)
            .setIsBrowsable(false)
            .setIsPlayable(true)
            .apply {
                if (t.artKey.isNotEmpty()) {
                    artwork(t.artKey, ArtSize.MINIATURE)?.let { setArtworkData(it, MediaMetadata.PICTURE_TYPE_FRONT_COVER) }
                }
            }
            .build()
        val item = MediaItem.Builder().setMediaId(REPRISE).setMediaMetadata(meta).build()
        MediaItemsWithStartPosition(listOf(item), 0, s.positionMs)
    }
}

/** Albums présentés en grille dans la voiture. */
private val GRILLE = Bundle().apply {
    putInt(MediaConstants.EXTRAS_KEY_CONTENT_STYLE_BROWSABLE, MediaConstants.EXTRAS_VALUE_CONTENT_STYLE_GRID_ITEM)
}
