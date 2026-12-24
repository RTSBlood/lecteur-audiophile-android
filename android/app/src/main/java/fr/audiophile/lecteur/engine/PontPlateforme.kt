package fr.audiophile.lecteur.engine

import android.content.Context
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioMixerAttributes
import android.os.Build
import android.util.Log
import fr.audiophile.lecteur.core.OutputContent
import fr.audiophile.lecteur.core.OutputRequest
import fr.audiophile.lecteur.core.PlatformBridge
import fr.audiophile.lecteur.core.PreferredFormat
import fr.audiophile.lecteur.core.PreparedOutput

/**
 * Appels synchrones du moteur Rust vers Android. Avant chaque ouverture de la
 * sortie, configure si demandé le mixeur USB « bit-perfect » d'Android 14 à la
 * fréquence exacte du morceau, et indique au moteur le format à utiliser.
 */
class PontPlateforme(private val context: Context) : PlatformBridge {

    private val neutre = PreparedOutput(format = PreferredFormat.AUTO, bitPerfect = false)

    /**
     * Ordre de préférence des formats : toujours un format qui transporte les
     * échantillons de la source sans arrondi. Le DoP exige un entier (les
     * marqueurs DSD occupent l'octet de poids fort) ; une source 32 bits
     * entiers exige des entiers 32 bits (le flottant n'a que 24 bits de
     * mantisse) ; un décodage avec perte, en flottant, reste en flottant.
     *
     * Une source 16 bits demande aussi 32 ou 24 bits (elle y passe sans perte) :
     * la sortie reste ouverte tant que la fréquence ne change pas, et un morceau
     * 24 bits enchaîné ensuite serait sinon réduit à 16 bits. Le 16 bits ne sert
     * que si le DAC n'accepte rien d'autre.
     */
    private fun ordre(request: OutputRequest): List<Int> = when {
        request.content == OutputContent.DOP -> listOf(
            AudioFormat.ENCODING_PCM_32BIT,
            AudioFormat.ENCODING_PCM_24BIT_PACKED,
        )
        request.bits > 24u -> listOf(
            AudioFormat.ENCODING_PCM_32BIT,
            AudioFormat.ENCODING_PCM_FLOAT,
            AudioFormat.ENCODING_PCM_24BIT_PACKED,
        )
        request.bits > 16u -> listOf(
            AudioFormat.ENCODING_PCM_32BIT,
            AudioFormat.ENCODING_PCM_24BIT_PACKED,
            AudioFormat.ENCODING_PCM_FLOAT,
        )
        request.bits > 0u -> listOf(
            AudioFormat.ENCODING_PCM_32BIT,
            AudioFormat.ENCODING_PCM_24BIT_PACKED,
            AudioFormat.ENCODING_PCM_FLOAT,
            AudioFormat.ENCODING_PCM_16BIT,
        )
        else -> listOf(
            AudioFormat.ENCODING_PCM_FLOAT,
            AudioFormat.ENCODING_PCM_32BIT,
            AudioFormat.ENCODING_PCM_24BIT_PACKED,
            AudioFormat.ENCODING_PCM_16BIT,
        )
    }

    override fun prepareOutput(request: OutputRequest): PreparedOutput {
        Capacites.reverifier()
        if (Build.VERSION.SDK_INT < 34 || request.content == OutputContent.PASSTHROUGH) return neutre
        val am = context.getSystemService(AudioManager::class.java)
        val usb = Capacites.sortieUsb(context) ?: return neutre
        if (!request.bitPerfectUsb) {
            try {
                am.clearPreferredMixerAttributes(Capacites.attributsMusique, usb)
            } catch (e: Exception) {
                Log.w("PontPlateforme", "clearPreferredMixerAttributes", e)
            }
            return neutre
        }
        return try {
            val candidats = am.getSupportedMixerAttributes(usb).filter {
                it.mixerBehavior == AudioMixerAttributes.MIXER_BEHAVIOR_BIT_PERFECT &&
                    it.format.sampleRate == request.sampleRate.toInt() &&
                    it.format.channelCount == request.channels.toInt()
            }
            val choix = ordre(request).firstNotNullOfOrNull { enc -> candidats.firstOrNull { it.format.encoding == enc } }
                ?: return neutre
            if (!am.setPreferredMixerAttributes(Capacites.attributsMusique, usb, choix)) return neutre
            val format = when (choix.format.encoding) {
                AudioFormat.ENCODING_PCM_FLOAT -> PreferredFormat.FLOTTANT
                AudioFormat.ENCODING_PCM_16BIT -> PreferredFormat.PCM16
                AudioFormat.ENCODING_PCM_24BIT_PACKED -> PreferredFormat.PCM24
                else -> PreferredFormat.PCM32
            }
            PreparedOutput(format = format, bitPerfect = true)
        } catch (e: Exception) {
            Log.w("PontPlateforme", "mode bit-perfect indisponible", e)
            neutre
        }
    }
}
