package fr.audiophile.lecteur.engine

import fr.audiophile.lecteur.R
import fr.audiophile.lecteur.tr
import android.content.Context
import android.media.AudioAttributes
import android.media.AudioDeviceCallback
import android.media.AudioDeviceInfo
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioMixerAttributes
import android.media.AudioTrack
import android.media.MediaCodecList
import android.media.Spatializer
import android.os.Build
import android.os.Handler
import android.os.Looper
import fr.audiophile.lecteur.core.DeviceCaps
import fr.audiophile.lecteur.core.HwDecoder
import fr.audiophile.lecteur.core.OutputKind
import java.util.concurrent.Executors

/**
 * Interroge Android sur les capacités audio : décodeurs Dolby/DTS matériels
 * (MediaCodecList), Spatializer (Android 12L+), périphérique de sortie actif,
 * fréquences et canaux acceptés, passthrough et mixeur bit-perfect.
 */
object Capacites {
    private val MIMES = listOf(
        "audio/eac3-joc", "audio/eac3", "audio/ac3", "audio/ac4",
        "audio/true-hd", "audio/vnd.dts", "audio/vnd.dts.hd",
    )

    val attributsMusique: AudioAttributes = AudioAttributes.Builder()
        .setUsage(AudioAttributes.USAGE_MEDIA)
        .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
        .build()

    private fun decodeursMateriels(): List<HwDecoder> {
        val out = mutableListOf<HwDecoder>()
        val infos = try {
            MediaCodecList(MediaCodecList.ALL_CODECS).codecInfos
        } catch (e: Exception) {
            emptyArray()
        }
        for (info in infos) {
            if (info.isEncoder) continue
            for (type in info.supportedTypes) {
                val mime = type.lowercase()
                if (mime !in MIMES) continue
                val canaux = try {
                    info.getCapabilitiesForType(type).audioCapabilities?.maxInputChannelCount ?: 2
                } catch (e: Exception) {
                    2
                }
                out += HwDecoder(mime = mime, name = info.name, maxChannels = canaux.toUInt())
            }
        }
        // Les décodeurs des constructeurs (Dolby) passent avant les décodeurs
        // logiciels génériques de Google.
        return out.sortedBy { d ->
            val n = d.name.lowercase()
            if (n.startsWith("c2.android") || n.startsWith("omx.google")) 1 else 0
        }
    }

    private fun sortieActive(am: AudioManager): AudioDeviceInfo? {
        if (Build.VERSION.SDK_INT >= 33) {
            am.getAudioDevicesForAttributes(attributsMusique).firstOrNull()?.let { routee ->
                // La liste « routée » ne contient pas les profils détaillés :
                // on retrouve le périphérique complet par son identifiant.
                am.getDevices(AudioManager.GET_DEVICES_OUTPUTS).firstOrNull { it.id == routee.id }?.let { return it }
            }
        }
        val sorties = am.getDevices(AudioManager.GET_DEVICES_OUTPUTS)
        val priorite = listOf(
            AudioDeviceInfo.TYPE_USB_HEADSET, AudioDeviceInfo.TYPE_USB_DEVICE,
            AudioDeviceInfo.TYPE_BLE_HEADSET, AudioDeviceInfo.TYPE_BLUETOOTH_A2DP,
            AudioDeviceInfo.TYPE_WIRED_HEADPHONES, AudioDeviceInfo.TYPE_WIRED_HEADSET,
            AudioDeviceInfo.TYPE_HDMI, AudioDeviceInfo.TYPE_HDMI_ARC, AudioDeviceInfo.TYPE_HDMI_EARC,
            AudioDeviceInfo.TYPE_BUILTIN_SPEAKER,
        )
        for (t in priorite) sorties.firstOrNull { it.type == t }?.let { return it }
        return sorties.firstOrNull()
    }

    fun typeSortie(d: AudioDeviceInfo?): OutputKind = when (d?.type) {
        AudioDeviceInfo.TYPE_BUILTIN_SPEAKER, AudioDeviceInfo.TYPE_BUILTIN_EARPIECE -> OutputKind.HAUT_PARLEUR
        AudioDeviceInfo.TYPE_WIRED_HEADPHONES, AudioDeviceInfo.TYPE_WIRED_HEADSET -> OutputKind.FILAIRE
        AudioDeviceInfo.TYPE_BLUETOOTH_A2DP, AudioDeviceInfo.TYPE_BLE_HEADSET,
        AudioDeviceInfo.TYPE_BLE_SPEAKER -> OutputKind.BLUETOOTH
        AudioDeviceInfo.TYPE_USB_DEVICE, AudioDeviceInfo.TYPE_USB_HEADSET -> OutputKind.USB
        AudioDeviceInfo.TYPE_HDMI, AudioDeviceInfo.TYPE_HDMI_ARC, AudioDeviceInfo.TYPE_HDMI_EARC -> OutputKind.HDMI
        else -> OutputKind.AUTRE
    }

    private fun nomSortie(d: AudioDeviceInfo?): String {
        if (d == null) return tr(R.string.out_other)
        val type = when (typeSortie(d)) {
            OutputKind.HAUT_PARLEUR -> tr(R.string.out_speaker)
            OutputKind.FILAIRE -> tr(R.string.out_wired)
            OutputKind.BLUETOOTH -> "Bluetooth"
            OutputKind.USB -> tr(R.string.out_usb_dac)
            OutputKind.HDMI -> "HDMI"
            OutputKind.AUTRE -> tr(R.string.out_other)
        }
        val nom = d.productName?.toString().orEmpty()
        return if (nom.isBlank() || typeSortie(d) == OutputKind.HAUT_PARLEUR) type else "$type · $nom"
    }

    @Suppress("DEPRECATION")
    private fun directSupporte(am: AudioManager, f: AudioFormat): Boolean =
        if (Build.VERSION.SDK_INT >= 33) {
            AudioManager.getDirectPlaybackSupport(f, attributsMusique) != AudioManager.DIRECT_PLAYBACK_NOT_SUPPORTED
        } else {
            AudioTrack.isDirectPlaybackSupported(f, attributsMusique)
        }

    private fun passthrough(am: AudioManager): List<String> {
        if (Build.VERSION.SDK_INT < 29) return emptyList()
        val formats = mutableListOf<Pair<String, Int>>(
            "ac3" to AudioFormat.ENCODING_AC3,
            "eac3" to AudioFormat.ENCODING_E_AC3,
            "dts" to AudioFormat.ENCODING_DTS,
            "dts-hd" to AudioFormat.ENCODING_DTS_HD,
            "truehd" to AudioFormat.ENCODING_DOLBY_TRUEHD,
        )
        formats += "eac3-joc" to AudioFormat.ENCODING_E_AC3_JOC
        return formats.filter { (_, enc) ->
            try {
                val f = AudioFormat.Builder()
                    .setEncoding(enc)
                    .setSampleRate(48000)
                    .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
                    .build()
                directSupporte(am, f)
            } catch (e: Exception) {
                false
            }
        }.map { it.first }
    }

    fun interroger(context: Context): DeviceCaps {
        val am = context.getSystemService(AudioManager::class.java)
        val sortie = sortieActive(am)
        val kind = typeSortie(sortie)

        var spDispo = false
        var spActif = false
        var spMulti = false
        var spStereo = false
        var suivi = false
        if (Build.VERSION.SDK_INT >= 32) {
            val sp: Spatializer = am.spatializer
            spDispo = sp.immersiveAudioLevel != Spatializer.SPATIALIZER_IMMERSIVE_LEVEL_NONE
            spActif = sp.isAvailable && sp.isEnabled
            // Le spatialiseur accepte-t-il ce masque de canaux sur la sortie
            // actuelle ? (sinon le flux n'est pas transformé)
            fun accepte(masque: Int): Boolean = try {
                val f = AudioFormat.Builder()
                    .setEncoding(AudioFormat.ENCODING_PCM_FLOAT)
                    .setSampleRate(48000)
                    .setChannelMask(masque)
                    .build()
                sp.canBeSpatialized(attributsMusique, f)
            } catch (e: Exception) {
                false
            }
            spMulti = accepte(AudioFormat.CHANNEL_OUT_5POINT1)
            spStereo = accepte(AudioFormat.CHANNEL_OUT_STEREO)
            if (Build.VERSION.SDK_INT >= 33) suivi = sp.isHeadTrackerAvailable
        }

        val maxRate = sortie?.sampleRates?.maxOrNull() ?: 0
        val maxCanaux = when (kind) {
            OutputKind.HDMI, OutputKind.USB -> sortie?.channelCounts?.maxOrNull() ?: 2
            else -> 2
        }
        var bitPerfect = false
        if (Build.VERSION.SDK_INT >= 34 && sortie != null && kind == OutputKind.USB) {
            bitPerfect = try {
                am.getPreferredMixerAttributes(attributsMusique, sortie)?.mixerBehavior ==
                    AudioMixerAttributes.MIXER_BEHAVIOR_BIT_PERFECT
            } catch (e: Exception) {
                false
            }
        }

        return DeviceCaps(
            apiLevel = Build.VERSION.SDK_INT,
            hwDecoders = decodeursMateriels(),
            spatializerAvailable = spDispo,
            spatializerEnabled = spActif,
            spatializerMultichannel = spMulti,
            spatializerStereo = spStereo,
            headTracking = suivi,
            outputKind = kind,
            outputName = nomSortie(sortie),
            maxSampleRate = maxRate.toUInt(),
            maxChannels = maxCanaux.coerceAtLeast(2).toUInt(),
            passthroughFormats = if (kind == OutputKind.HDMI || kind == OutputKind.USB) passthrough(am) else emptyList(),
            usbDac = kind == OutputKind.USB,
            bitPerfectActive = bitPerfect,
        )
    }

    @Volatile
    private var verification: (() -> Unit)? = null

    /**
     * Réinterroge Android peu après l'ouverture d'une sortie : changer de
     * sortie depuis le panneau multimédia n'ajoute ni ne retire d'appareil.
     */
    fun reverifier() {
        verification?.invoke()
    }

    /** Signale tout changement de sortie (casque branché, Bluetooth, DAC…). */
    fun surveiller(context: Context, rappel: (DeviceCaps) -> Unit) {
        val am = context.getSystemService(AudioManager::class.java)
        val handler = Handler(Looper.getMainLooper())
        var derniere: DeviceCaps? = null
        val executor = Executors.newSingleThreadExecutor()
        val maj = Runnable {
            executor.execute {
                val c = interroger(context)
                if (c != derniere) {
                    derniere = c
                    rappel(c)
                }
            }
        }
        val bientot = {
            handler.removeCallbacks(maj)
            handler.postDelayed(maj, 400)
            Unit
        }
        verification = bientot
        am.registerAudioDeviceCallback(object : AudioDeviceCallback() {
            override fun onAudioDevicesAdded(addedDevices: Array<out AudioDeviceInfo>?) = bientot()

            override fun onAudioDevicesRemoved(removedDevices: Array<out AudioDeviceInfo>?) = bientot()
        }, handler)
        if (Build.VERSION.SDK_INT >= 32) {
            val sp = am.spatializer
            sp.addOnSpatializerStateChangedListener(executor, object : Spatializer.OnSpatializerStateChangedListener {
                override fun onSpatializerEnabledChanged(spat: Spatializer, enabled: Boolean) {
                    handler.post(maj)
                }

                override fun onSpatializerAvailableChanged(spat: Spatializer, available: Boolean) {
                    handler.post(maj)
                }
            })
        }
    }

    private fun identite(d: AudioDeviceInfo) = "${d.type}/${d.productName}"

    /** Casque, écouteurs ou DAC par lequel la musique sort, `null` sinon (haut-parleur). */
    fun casqueActif(context: Context): String? {
        val sortie = sortieActive(context.getSystemService(AudioManager::class.java)) ?: return null
        return when (typeSortie(sortie)) {
            OutputKind.FILAIRE, OutputKind.BLUETOOTH, OutputKind.USB -> identite(sortie)
            else -> null
        }
    }

    /** La sortie relevée par [casqueActif] est-elle toujours branchée ? */
    fun estBranche(context: Context, casque: String): Boolean =
        context.getSystemService(AudioManager::class.java)
            .getDevices(AudioManager.GET_DEVICES_OUTPUTS)
            .any { identite(it) == casque }

    /** Sortie USB actuelle, pour le mode bit-perfect. */
    fun sortieUsb(context: Context): AudioDeviceInfo? {
        val am = context.getSystemService(AudioManager::class.java)
        return am.getDevices(AudioManager.GET_DEVICES_OUTPUTS).firstOrNull {
            it.type == AudioDeviceInfo.TYPE_USB_DEVICE || it.type == AudioDeviceInfo.TYPE_USB_HEADSET
        }
    }
}
