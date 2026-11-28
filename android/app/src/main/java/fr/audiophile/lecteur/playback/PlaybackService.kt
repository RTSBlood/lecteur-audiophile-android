package fr.audiophile.lecteur.playback

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.media.AudioFocusRequest
import android.media.AudioManager
import androidx.annotation.OptIn
import androidx.core.content.ContextCompat
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.DefaultMediaNotificationProvider
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSessionService
import fr.audiophile.lecteur.Francais
import fr.audiophile.lecteur.R
import fr.audiophile.lecteur.core.PlaybackStatus
import fr.audiophile.lecteur.engine.Capacites
import fr.audiophile.lecteur.engine.Moteur
import fr.audiophile.lecteur.ui.MainActivity
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/**
 * Service de lecture au premier plan : MediaSession (notification avec
 * pochette et barre de progression, écran de verrouillage, AVRCP, boutons du
 * casque), focus audio avec atténuation, pause au débranchement du casque.
 */
@OptIn(UnstableApi::class)
class PlaybackService : MediaSessionService() {

    private companion object {
        /** Sauvegarde régulière de la position pendant la lecture (HyperOS
         *  peut arrêter l'application sans prévenir). */
        const val SAUVEGARDE_MS = 20_000L
    }

    private var session: MediaSession? = null
    private lateinit var player: RustPlayer
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private lateinit var audioManager: AudioManager
    private var focusRequest: AudioFocusRequest? = null
    private var aLeFocus = false
    private var repriseApresPerte = false
    private var bruitEnregistre = false
    private var sauvegarde: Job? = null

    private val bruyant = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            if (intent.action == AudioManager.ACTION_AUDIO_BECOMING_NOISY) {
                Moteur.lancer { pause() }
            }
        }
    }

    private val ecouteurFocus = AudioManager.OnAudioFocusChangeListener { change ->
        when (change) {
            AudioManager.AUDIOFOCUS_GAIN -> {
                aLeFocus = true
                Moteur.lancer { setDucking(false) }
                if (repriseApresPerte) {
                    repriseApresPerte = false
                    Moteur.lancer { play() }
                }
            }
            // L'atténuation est faite par le moteur (appliquée en temps réel,
            // y compris en sortie exclusive ou bit-perfect où le système ne
            // peut pas atténuer lui-même).
            AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK -> Moteur.lancer { setDucking(true) }
            AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> {
                repriseApresPerte = Moteur.etat.value?.status == PlaybackStatus.LECTURE
                Moteur.lancer { pause() }
            }
            AudioManager.AUDIOFOCUS_LOSS -> {
                aLeFocus = false
                repriseApresPerte = false
                Moteur.lancer { pause() }
            }
        }
    }

    override fun attachBaseContext(base: Context) {
        super.attachBaseContext(Francais.wrap(base))
    }

    override fun onCreate() {
        super.onCreate()
        audioManager = getSystemService(AudioManager::class.java)
        player = RustPlayer(mainLooper)

        val ouvrir = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        session = MediaSession.Builder(this, player)
            .setSessionActivity(ouvrir)
            .build()

        val notifications = DefaultMediaNotificationProvider.Builder(this)
            .setChannelName(R.string.canal_lecture)
            .build()
        notifications.setSmallIcon(R.drawable.ic_notification)
        setMediaNotificationProvider(notifications)

        scope.launch {
            Moteur.etat.collect { s -> player.maj(s) }
        }
        scope.launch {
            // Le focus et la session ne dépendent que des changements de statut.
            Moteur.etat.map { it?.status }.distinctUntilChanged().collect { gererStatut(it) }
        }
        scope.launch {
            Moteur.file.collect { player.majFile(it) }
        }
    }

    private var dernierStatut: PlaybackStatus? = null

    private fun gererStatut(status: PlaybackStatus?) {
        val joue = status == PlaybackStatus.LECTURE || status == PlaybackStatus.CHARGEMENT
        val jouait = dernierStatut == PlaybackStatus.LECTURE || dernierStatut == PlaybackStatus.CHARGEMENT
        dernierStatut = status
        if (joue && !aLeFocus) {
            val req = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                .setAudioAttributes(Capacites.attributsMusique)
                .setWillPauseWhenDucked(true)
                .setOnAudioFocusChangeListener(ecouteurFocus)
                .build()
            focusRequest = req
            aLeFocus = audioManager.requestAudioFocus(req) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED
            if (!aLeFocus) Moteur.lancer { pause() }
        }
        if (joue && !bruitEnregistre) {
            ContextCompat.registerReceiver(
                this,
                bruyant,
                IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY),
                ContextCompat.RECEIVER_NOT_EXPORTED,
            )
            bruitEnregistre = true
        } else if (!joue && bruitEnregistre) {
            unregisterReceiver(bruyant)
            bruitEnregistre = false
        }
        if (status == PlaybackStatus.ARRET || status == PlaybackStatus.TERMINE) {
            focusRequest?.let { audioManager.abandonAudioFocusRequest(it) }
            aLeFocus = false
        }
        // Session : à l'arrêt de la lecture (une seule fois), puis
        // régulièrement pendant la lecture.
        if (jouait && !joue) Moteur.lancer { saveSession() }
        if (joue && sauvegarde?.isActive != true) {
            sauvegarde = scope.launch {
                while (isActive) {
                    delay(SAUVEGARDE_MS)
                    Moteur.lancer { saveSession() }
                }
            }
        } else if (!joue) {
            sauvegarde?.cancel()
            sauvegarde = null
        }
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo): MediaSession? = session

    override fun onTaskRemoved(rootIntent: Intent?) {
        val s = Moteur.etat.value?.status
        if (s != PlaybackStatus.LECTURE && s != PlaybackStatus.CHARGEMENT) {
            stopSelf()
        }
    }

    override fun onDestroy() {
        Moteur.lancer { saveSession() }
        if (bruitEnregistre) {
            unregisterReceiver(bruyant)
            bruitEnregistre = false
        }
        focusRequest?.let { audioManager.abandonAudioFocusRequest(it) }
        session?.run {
            player.release()
            release()
        }
        session = null
        scope.cancel()
        super.onDestroy()
    }
}
