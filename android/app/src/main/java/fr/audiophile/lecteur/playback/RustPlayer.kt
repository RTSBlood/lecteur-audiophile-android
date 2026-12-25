package fr.audiophile.lecteur.playback

import fr.audiophile.lecteur.R
import fr.audiophile.lecteur.tr
import android.os.Handler
import android.os.Looper
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.Player
import androidx.media3.common.SimpleBasePlayer
import androidx.media3.common.util.UnstableApi
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import com.google.common.util.concurrent.SettableFuture
import fr.audiophile.lecteur.core.ArtSize
import fr.audiophile.lecteur.core.PlaybackStatus
import fr.audiophile.lecteur.core.PlayerSnapshot
import fr.audiophile.lecteur.core.QueueItem
import fr.audiophile.lecteur.core.QueueState
import fr.audiophile.lecteur.core.RepeatMode
import fr.audiophile.lecteur.engine.CacheFile
import fr.audiophile.lecteur.engine.Moteur
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

/**
 * Adaptateur Media3 : expose l'état du moteur Rust à la MediaSession
 * (notification, écran de verrouillage, Bluetooth AVRCP, boutons du casque)
 * et relaie les commandes vers Rust. Le son lui-même est produit par Rust.
 *
 * La file Media3 est une fenêtre de quelques dizaines de morceaux autour du
 * morceau courant : une file de 10 000 morceaux ne crée jamais 10 000
 * éléments Media3, et la fenêtre n'est relue que lorsque la file change ou
 * que le morceau courant s'approche de ses bords.
 *
 * `onPause` : pause demandée depuis une commande externe (casque, notification…).
 */
@UnstableApi
class RustPlayer(looper: Looper, private val onPause: () -> Unit) : SimpleBasePlayer(looper) {

    private companion object {
        const val RAYON = 20
        const val MARGE = 4
    }

    private val handler = Handler(looper)
    private var etat: PlayerSnapshot? = null
    private var etatFile: QueueState? = null
    private var fenetre: List<QueueItem> = emptyList()
    private var fenetreDebut = 0
    private var fenetreVersion: ULong? = null
    private var playlist: List<MediaItemData> = emptyList()
    private var pochetteCle: String? = null
    private var pochette: ByteArray? = null
    private var chargement: Job? = null

    /**
     * Pause imposée par Android (appel), à la fin de laquelle la lecture
     * reprendra. Annoncée à Media3 comme une interruption et non comme une
     * pause : le service reste au premier plan, sans quoi le système pourrait
     * arrêter l'application pendant un long appel.
     */
    var interrompu = false
        set(v) {
            if (field == v) return
            field = v
            invalidateState()
        }

    private val commandes = Player.Commands.Builder()
        .addAll(
            Player.COMMAND_PLAY_PAUSE,
            Player.COMMAND_STOP,
            Player.COMMAND_SEEK_TO_DEFAULT_POSITION,
            Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM,
            Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM,
            Player.COMMAND_SEEK_TO_PREVIOUS,
            Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM,
            Player.COMMAND_SEEK_TO_NEXT,
            Player.COMMAND_SEEK_TO_MEDIA_ITEM,
            Player.COMMAND_SET_MEDIA_ITEM,
            Player.COMMAND_SET_SHUFFLE_MODE,
            Player.COMMAND_SET_REPEAT_MODE,
            Player.COMMAND_GET_CURRENT_MEDIA_ITEM,
            Player.COMMAND_GET_TIMELINE,
            Player.COMMAND_GET_METADATA,
            Player.COMMAND_GET_AUDIO_ATTRIBUTES,
            Player.COMMAND_RELEASE,
        )
        .build()

    private fun indexCourant(): Int = (etat?.queueIndex ?: etatFile?.currentIndex)?.toInt() ?: 0

    /** Nouvel instantané du moteur. */
    fun maj(snapshot: PlayerSnapshot?) {
        etat = snapshot
        val cle = snapshot?.current?.artKey
        if (cle != pochetteCle) {
            pochetteCle = cle
            pochette = null
            if (!cle.isNullOrEmpty()) {
                Moteur.lancer {
                    val data = artwork(cle, ArtSize.GRANDE)
                    handler.post {
                        if (pochetteCle == cle) {
                            pochette = data
                            reconstruire()
                            invalidateState()
                        }
                    }
                }
            }
        }
        if (!fenetreAJour()) rechargerFenetre() else reconstruire()
        invalidateState()
    }

    /** La file a changé (contenu, ordre, aléatoire). */
    fun majFile(s: QueueState?) {
        etatFile = s
        rechargerFenetre()
    }

    private fun fenetreAJour(): Boolean {
        val s = etatFile ?: return true
        if (s.length == 0u) return fenetre.isEmpty()
        if (fenetreVersion != s.version || fenetre.isEmpty()) return false
        val i = indexCourant()
        val bas = if (fenetreDebut == 0) 0 else fenetreDebut + MARGE
        val fin = fenetreDebut + fenetre.size
        val haut = if (fin >= s.length.toInt()) fin - 1 else fin - 1 - MARGE
        return i in bas..haut
    }

    private fun rechargerFenetre() {
        val s = etatFile
        if (s == null || s.length == 0u) {
            fenetre = emptyList()
            fenetreDebut = 0
            fenetreVersion = s?.version
            reconstruire()
            invalidateState()
            return
        }
        val debut = (indexCourant() - RAYON).coerceAtLeast(0)
        chargement?.cancel()
        chargement = Moteur.scope.launch(Dispatchers.IO) {
            val tranche = CacheFile.fenetre(debut, 2 * RAYON + 1) ?: return@launch
            handler.post {
                fenetre = tranche.items
                fenetreDebut = tranche.start.toInt()
                fenetreVersion = tranche.version
                reconstruire()
                invalidateState()
            }
        }
    }

    private fun reconstruire() {
        val courant = indexCourant() - fenetreDebut
        playlist = fenetre.mapIndexed { i, q ->
            val t = q.track
            val meta = MediaMetadata.Builder()
                .setTitle(t.title)
                .setArtist(t.artist.ifEmpty { tr(R.string.unknown_artist) })
                .setAlbumTitle(t.album)
                .setAlbumArtist(t.albumArtist)
                .setGenre(t.genre)
                .setTrackNumber(t.trackNo.toInt())
                .setDiscNumber(t.discNo.toInt())
                .setIsPlayable(true)
                .setIsBrowsable(false)
                .apply {
                    if (i == courant && pochette != null) {
                        setArtworkData(pochette, MediaMetadata.PICTURE_TYPE_FRONT_COVER)
                    }
                }
                .build()
            val item = MediaItem.Builder()
                .setMediaId(q.uid.toString())
                .setMediaMetadata(meta)
                .build()
            MediaItemData.Builder(q.uid.toLong())
                .setMediaItem(item)
                .setDurationUs(if (t.durationMs > 0) t.durationMs * 1000 else C.TIME_UNSET)
                .setIsSeekable(true)
                .build()
        }
    }

    override fun getState(): State {
        val s = etat
        val index = (indexCourant() - fenetreDebut).coerceIn(0, (playlist.size - 1).coerceAtLeast(0))
        val enLecture = s?.status == PlaybackStatus.LECTURE || s?.status == PlaybackStatus.CHARGEMENT
        val interruption = interrompu && s?.status == PlaybackStatus.PAUSE
        val etatLecture = when {
            playlist.isEmpty() || s == null -> Player.STATE_IDLE
            s.status == PlaybackStatus.CHARGEMENT -> Player.STATE_BUFFERING
            s.status == PlaybackStatus.TERMINE -> Player.STATE_ENDED
            s.status == PlaybackStatus.ARRET -> Player.STATE_IDLE
            else -> Player.STATE_READY
        }
        val builder = State.Builder()
            .setAvailableCommands(commandes)
            .setPlayWhenReady(enLecture || interruption, Player.PLAY_WHEN_READY_CHANGE_REASON_USER_REQUEST)
            .setPlaybackSuppressionReason(
                if (interruption) Player.PLAYBACK_SUPPRESSION_REASON_TRANSIENT_AUDIO_FOCUS_LOSS
                else Player.PLAYBACK_SUPPRESSION_REASON_NONE
            )
            .setPlaybackState(etatLecture)
            .setAudioAttributes(
                AudioAttributes.Builder()
                    .setUsage(C.USAGE_MEDIA)
                    .setContentType(C.AUDIO_CONTENT_TYPE_MUSIC)
                    .build()
            )
            // La file Rust est déjà dans l'ordre de lecture (aléatoire compris)
            // et la chronologie Media3 suit l'ordre de la liste : l'état réel
            // est annoncé aux contrôleurs (Bluetooth, écran de verrouillage).
            .setShuffleModeEnabled(s?.shuffle == true)
            .setRepeatMode(
                when (s?.repeat) {
                    RepeatMode.TOUT -> Player.REPEAT_MODE_ALL
                    RepeatMode.UN -> Player.REPEAT_MODE_ONE
                    else -> Player.REPEAT_MODE_OFF
                }
            )
            .setPlaylist(playlist)
        if (playlist.isNotEmpty()) {
            builder.setCurrentMediaItemIndex(index)
            builder.setContentPositionMs { Moteur.positionMs() }
        }
        return builder.build()
    }

    private fun fait(): ListenableFuture<*> = Futures.immediateVoidFuture()

    override fun handleSetPlayWhenReady(playWhenReady: Boolean): ListenableFuture<*> {
        if (!playWhenReady) onPause()
        Moteur.commander { if (playWhenReady) play() else pause() }
        return fait()
    }

    override fun handlePrepare(): ListenableFuture<*> = fait()

    /**
     * Élément choisi depuis Android Auto ou l'assistant, ou session à reprendre.
     * La file, elle, reste celle du moteur.
     */
    override fun handleSetMediaItems(
        mediaItems: MutableList<MediaItem>,
        startIndex: Int,
        startPositionMs: Long,
    ): ListenableFuture<*> {
        val id = mediaItems.firstOrNull()?.mediaId.orEmpty()
        // Session à reprendre : le moteur l'a déjà restaurée.
        if (id.isEmpty() || id == Catalogue.REPRISE) return fait()
        // Media3 attend que la nouvelle file soit chargée : d'ici là, il
        // croirait encore l'ancienne terminée et la relancerait.
        val charge = SettableFuture.create<Unit>()
        Moteur.commander {
            try {
                with(Catalogue) { jouer(id) }
            } finally {
                charge.set(Unit)
            }
        }
        return charge
    }

    override fun handleStop(): ListenableFuture<*> {
        onPause()
        Moteur.commander { pause() }
        return fait()
    }

    override fun handleRelease(): ListenableFuture<*> {
        chargement?.cancel()
        return fait()
    }

    override fun handleSeek(mediaItemIndex: Int, positionMs: Long, seekCommand: Int): ListenableFuture<*> {
        // L'entrée visée, d'après la fenêtre que voit le contrôleur.
        val cible = fenetre.getOrNull(mediaItemIndex)?.uid
        Moteur.commander {
            when (seekCommand) {
                Player.COMMAND_SEEK_TO_NEXT, Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM -> next()
                Player.COMMAND_SEEK_TO_PREVIOUS, Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM -> previous()
                Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM -> seek(positionMs.coerceAtLeast(0))
                else -> {
                    if (cible != null && cible != Moteur.etat.value?.currentUid) jumpTo(cible, true)
                    if (positionMs > 0 && positionMs != C.TIME_UNSET) seek(positionMs)
                }
            }
        }
        return fait()
    }

    override fun handleSetShuffleModeEnabled(shuffleModeEnabled: Boolean): ListenableFuture<*> {
        Moteur.commander { setShuffle(shuffleModeEnabled) }
        return fait()
    }

    override fun handleSetRepeatMode(repeatMode: Int): ListenableFuture<*> {
        Moteur.commander {
            setRepeat(
                when (repeatMode) {
                    Player.REPEAT_MODE_ALL -> RepeatMode.TOUT
                    Player.REPEAT_MODE_ONE -> RepeatMode.UN
                    else -> RepeatMode.DESACTIVE
                }
            )
        }
        return fait()
    }
}
