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
import fr.audiophile.lecteur.Langue
import fr.audiophile.lecteur.R
import fr.audiophile.lecteur.core.MusicEngine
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

    /** Lecture à reprendre quand Android rendra le son (appel en cours…). */
    private var repriseApresPerte = false

    /** Casque utilisé au moment de l'interruption. */
    private var casqueAvantPerte: String? = null

    @Volatile
    private var attenue = false
    private val verrouAttenuation = Any()
    private var bruitEnregistre = false
    private var sauvegarde: Job? = null

    private val bruyant = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            if (intent.action == AudioManager.ACTION_AUDIO_BECOMING_NOISY) {
                // Débranché pendant un appel : ne pas reprendre sur le haut-parleur.
                repriseApresPerte = false
                Moteur.lancer { pause() }
                majSurveillanceCasque()
            }
        }
    }

    private val ecouteurFocus = AudioManager.OnAudioFocusChangeListener { change ->
        when (change) {
            AudioManager.AUDIOFOCUS_GAIN -> {
                aLeFocus = true
                attenuer(false)
                val casque = casqueAvantPerte
                val reprendre = repriseApresPerte && (casque == null || Capacites.estBranche(this, casque))
                repriseApresPerte = false
                if (reprendre) Moteur.lancer { play() } else majSurveillanceCasque()
            }
            // L'atténuation est faite par le moteur (appliquée en temps réel,
            // y compris en sortie exclusive ou bit-perfect où le système ne
            // peut pas atténuer lui-même).
            AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK -> attenuer(true)
            AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> {
                repriseApresPerte = Moteur.etat.value?.status == PlaybackStatus.LECTURE
                casqueAvantPerte = if (repriseApresPerte) Capacites.casqueActif(this) else null
                Moteur.lancer { pause() }
            }
            AudioManager.AUDIOFOCUS_LOSS -> {
                aLeFocus = false
                repriseApresPerte = false
                // Perte définitive : le signal de retour du son ne viendra pas.
                // La pause d'abord, pour ne pas remonter le volume avant elle.
                attenue = false
                Moteur.lancer {
                    pause()
                    transmettreAttenuation()
                }
                majSurveillanceCasque()
            }
        }
    }

    /**
     * Atténuation pendant une notification. Les commandes partent sur des fils
     * indépendants : chacune transmet le dernier état voulu, si bien que
     * l'ordre d'arrivée est sans effet.
     */
    private fun attenuer(oui: Boolean) {
        if (attenue == oui) return
        attenue = oui
        Moteur.lancer { transmettreAttenuation() }
    }

    private fun MusicEngine.transmettreAttenuation() = synchronized(verrouAttenuation) { setDucking(attenue) }

    /**
     * Surveille le débranchement du casque pendant la lecture, et aussi
     * pendant une interruption (appel) après laquelle elle doit reprendre.
     */
    private fun majSurveillanceCasque() {
        val joue = dernierStatut == PlaybackStatus.LECTURE || dernierStatut == PlaybackStatus.CHARGEMENT
        val utile = joue || repriseApresPerte
        if (utile == bruitEnregistre) return
        if (utile) {
            ContextCompat.registerReceiver(
                this,
                bruyant,
                IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY),
                ContextCompat.RECEIVER_NOT_EXPORTED,
            )
        } else {
            unregisterReceiver(bruyant)
        }
        bruitEnregistre = utile
    }

    override fun attachBaseContext(base: Context) {
        super.attachBaseContext(Langue.wrap(base))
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
            // Son accordé de nouveau : une atténuation antérieure ne vaut plus.
            if (aLeFocus) attenuer(false) else Moteur.lancer { pause() }
        }
        if (status == PlaybackStatus.ARRET || status == PlaybackStatus.TERMINE) {
            focusRequest?.let { audioManager.abandonAudioFocusRequest(it) }
            aLeFocus = false
            // Son rendu à Android : plus aucun signal de retour n'est attendu.
            repriseApresPerte = false
            attenuer(false)
        }
        majSurveillanceCasque()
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
        // Le moteur survit au service.
        attenuer(false)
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
