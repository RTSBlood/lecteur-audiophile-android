package fr.audiophile.lecteur.playback

import android.content.Intent
import androidx.annotation.OptIn
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.MediaButtonReceiver
import fr.audiophile.lecteur.engine.Moteur

/**
 * Bouton « lecture » du casque quand l'application est fermée : démarre le
 * service, qui reprend la session enregistrée. Sans session, ne démarre rien :
 * Android fermerait de force un service qui ne joue pas.
 */
@OptIn(UnstableApi::class)
class BoutonCasque : MediaButtonReceiver() {
    override fun shouldStartForegroundService(intent: Intent): Boolean = Moteur.repriseEnregistree()
}
