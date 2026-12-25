package fr.audiophile.lecteur.playback

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ServiceInfo
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.os.Build
import android.os.PowerManager
import android.util.Log
import androidx.annotation.OptIn
import androidx.core.app.NotificationChannelCompat
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.DefaultMediaNotificationProvider
import androidx.media3.session.MediaLibraryService
import androidx.media3.session.MediaSession
import fr.audiophile.lecteur.Langue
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
 * [Catalogue] ouvre la bibliothèque à Android Auto et reprend la dernière
 * session quand l'application a été fermée.
 */
@OptIn(UnstableApi::class)
class PlaybackService : MediaLibraryService() {

    private companion object {
        /** Sauvegarde régulière de la position pendant la lecture (HyperOS
         *  peut arrêter l'application sans prévenir). */
        const val SAUVEGARDE_MS = 20_000L

        /** Délai laissé à la lecture pour revenir après un appel. */
        const val REPRISE_MAX_MS = 5_000L

        /** Démarré par le bouton du casque : délai pour commencer à jouer. */
        const val DEMARRAGE_MAX_MS = 10_000L
    }

    private var session: MediaLibrarySession? = null
    private lateinit var player: RustPlayer
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private lateinit var audioManager: AudioManager
    private var focusRequest: AudioFocusRequest? = null
    private var aLeFocus = false

    /** Lecture à reprendre quand Android rendra le son (appel en cours…). */
    private var repriseApresPerte = false
        set(v) {
            field = v
            // Media3 garde alors le service au premier plan.
            player.interrompu = v
        }

    /** Android a repris le son pour un moment et ne l'a pas encore rendu. */
    private var interruption = false

    /** Casque utilisé au moment de l'interruption. */
    private var casqueAvantPerte: String? = null

    private var attenue = false
    private var bruitEnregistre = false
    private var sauvegarde: Job? = null

    /** La lecture a-t-elle commencé depuis la création du service ? */
    private var aJoue = false

    /** Le moteur se réveille moins souvent quand personne ne regarde. */
    private val ecran = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            val allume = intent.action == Intent.ACTION_SCREEN_ON
            Moteur.commander { setScreenOn(allume) }
        }
    }

    private val bruyant = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            if (intent.action == AudioManager.ACTION_AUDIO_BECOMING_NOISY) {
                // Débranché pendant un appel : ne pas reprendre sur le haut-parleur.
                repriseApresPerte = false
                Moteur.commander { pause() }
                majSurveillanceCasque()
            }
        }
    }

    private val ecouteurFocus = AudioManager.OnAudioFocusChangeListener { change ->
        when (change) {
            AudioManager.AUDIOFOCUS_GAIN -> {
                aLeFocus = true
                interruption = false
                attenuer(false)
                val casque = casqueAvantPerte
                if (repriseApresPerte && (casque == null || Capacites.estBranche(this, casque))) {
                    Moteur.commander { play() }
                    // La reprise reste annoncée jusqu'au retour effectif de la
                    // lecture : le service ne quitte pas le premier plan
                    // entre-temps. Pas au-delà, si elle échoue.
                    scope.launch {
                        delay(REPRISE_MAX_MS)
                        if (!interruption) annulerReprise()
                    }
                } else {
                    annulerReprise()
                }
            }
            // L'atténuation est faite par le moteur (appliquée en temps réel,
            // y compris en sortie exclusive ou bit-perfect où le système ne
            // peut pas atténuer lui-même).
            AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK -> attenuer(true)
            AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> {
                interruption = true
                // Seconde interruption avant la fin de la première : la
                // lecture est déjà en pause, la reprise prévue reste due.
                if (enLecture(Moteur.etat.value?.status)) {
                    repriseApresPerte = true
                    casqueAvantPerte = Capacites.casqueActif(this)
                }
                Moteur.commander { pause() }
            }
            AudioManager.AUDIOFOCUS_LOSS -> {
                aLeFocus = false
                interruption = false
                repriseApresPerte = false
                // Perte définitive : le signal de retour du son ne viendra pas.
                // La pause d'abord, pour ne pas remonter le volume avant elle.
                Moteur.commander { pause() }
                attenuer(false)
                majSurveillanceCasque()
            }
        }
    }

    /** Atténuation pendant une notification. */
    private fun attenuer(oui: Boolean) {
        if (attenue == oui) return
        attenue = oui
        Moteur.commander { setDucking(oui) }
    }

    /** Pause demandée (casque, montre, voiture…) ou reprise devenue impossible. */
    private fun annulerReprise() {
        if (repriseApresPerte) repriseApresPerte = false
        majSurveillanceCasque()
    }

    private fun enLecture(s: PlaybackStatus?) = s == PlaybackStatus.LECTURE || s == PlaybackStatus.CHARGEMENT

    /**
     * Surveille le débranchement du casque pendant la lecture, et aussi
     * pendant une interruption (appel) après laquelle elle doit reprendre.
     */
    private fun majSurveillanceCasque() {
        val utile = enLecture(dernierStatut) || repriseApresPerte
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
        player = RustPlayer(mainLooper, onPause = ::annulerReprise)

        val ouvrir = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        session = MediaLibrarySession.Builder(this, player, Catalogue(this, scope))
            .setSessionActivity(ouvrir)
            .build()

        val notifications = DefaultMediaNotificationProvider.Builder(this)
            .setChannelName(R.string.canal_lecture)
            .build()
        notifications.setSmallIcon(R.drawable.ic_notification)
        setMediaNotificationProvider(notifications)

        ContextCompat.registerReceiver(
            this,
            ecran,
            IntentFilter(Intent.ACTION_SCREEN_ON).apply { addAction(Intent.ACTION_SCREEN_OFF) },
            ContextCompat.RECEIVER_NOT_EXPORTED,
        )
        val allume = getSystemService(PowerManager::class.java).isInteractive
        Moteur.commander { setScreenOn(allume) }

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
        val joue = enLecture(status)
        if (joue) aJoue = true
        val jouait = enLecture(dernierStatut)
        dernierStatut = status
        // Lecture revenue, par la reprise prévue ou à la demande de
        // l'utilisateur pendant l'interruption : plus rien à reprendre.
        if (joue && (!jouait || !interruption)) repriseApresPerte = false
        if (joue && !aLeFocus) {
            val req = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                .setAudioAttributes(Capacites.attributsMusique)
                .setWillPauseWhenDucked(true)
                .setOnAudioFocusChangeListener(ecouteurFocus)
                .build()
            focusRequest = req
            aLeFocus = audioManager.requestAudioFocus(req) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED
            // Son accordé de nouveau : une atténuation antérieure ne vaut plus.
            if (aLeFocus) attenuer(false) else Moteur.commander { pause() }
        }
        if (status == PlaybackStatus.ARRET || status == PlaybackStatus.TERMINE) {
            focusRequest?.let { audioManager.abandonAudioFocusRequest(it) }
            aLeFocus = false
            // Son rendu à Android : plus aucun signal de retour n'est attendu.
            interruption = false
            repriseApresPerte = false
            attenuer(false)
        }
        majSurveillanceCasque()
        // Session : à l'arrêt de la lecture (une seule fois), puis
        // régulièrement pendant la lecture.
        if (jouait && !joue) Moteur.sauverSession()
        if (joue && sauvegarde?.isActive != true) {
            sauvegarde = scope.launch {
                while (isActive) {
                    delay(SAUVEGARDE_MS)
                    Moteur.sauverSession()
                }
            }
        } else if (!joue) {
            sauvegarde?.cancel()
            sauvegarde = null
        }
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo): MediaLibrarySession? = session

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == Intent.ACTION_MEDIA_BUTTON && !aJoue) {
            annoncerDemarrage()
            scope.launch {
                delay(DEMARRAGE_MAX_MS)
                // Rien à jouer finalement (fichier disparu, carte SD retirée…).
                if (!aJoue) {
                    ServiceCompat.stopForeground(this@PlaybackService, ServiceCompat.STOP_FOREGROUND_REMOVE)
                    stopSelf()
                }
            }
        }
        return super.onStartCommand(intent, flags, startId)
    }

    /**
     * Passe au premier plan sans attendre que la lecture commence : Android
     * ferme de force l'application si un service démarré par le bouton du
     * casque ne le fait pas en quelques secondes, et le moteur doit d'abord
     * démarrer. La notification de lecture prend ensuite la place de celle-ci.
     */
    private fun annoncerDemarrage() {
        val canal = DefaultMediaNotificationProvider.DEFAULT_CHANNEL_ID
        NotificationManagerCompat.from(this).createNotificationChannel(
            NotificationChannelCompat.Builder(canal, NotificationManagerCompat.IMPORTANCE_LOW)
                .setName(getString(R.string.canal_lecture))
                .build()
        )
        val notification = NotificationCompat.Builder(this, canal)
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle(getString(R.string.app_name))
            .build()
        val type = if (Build.VERSION.SDK_INT >= 29) ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK else 0
        try {
            ServiceCompat.startForeground(this, DefaultMediaNotificationProvider.DEFAULT_NOTIFICATION_ID, notification, type)
        } catch (e: Exception) {
            Log.w("PlaybackService", "premier plan refusé", e)
        }
    }

    override fun onTaskRemoved(rootIntent: Intent?) {
        if (!enLecture(Moteur.etat.value?.status) && !repriseApresPerte) {
            stopSelf()
        }
    }

    override fun onDestroy() {
        Moteur.sauverSession()
        // Le moteur survit au service.
        attenuer(false)
        unregisterReceiver(ecran)
        Moteur.commander { setScreenOn(true) }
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
