package fr.audiophile.lecteur.ui.components

import fr.audiophile.lecteur.R
import fr.audiophile.lecteur.tr
import fr.audiophile.lecteur.core.AudioBadge
import java.util.Locale

/** « 3:07 » ou « 1:02:45 ». */
fun formatDuree(ms: Long): String {
    if (ms <= 0) return "0:00"
    val total = ms / 1000
    val h = total / 3600
    val m = (total % 3600) / 60
    val s = total % 60
    return if (h > 0) String.format(Locale.getDefault(), "%d:%02d:%02d", h, m, s)
    else String.format(Locale.getDefault(), "%d:%02d", m, s)
}

/** « 2 h 14 min » pour un album ou une liste. */
fun formatDureeLongue(ms: Long): String {
    val min = ms / 60000
    return if (min >= 60) "${min / 60} h ${min % 60} min" else "$min min"
}

fun formatOctets(octets: Long): String {
    val unites = tr(R.string.byte_units).split(',')
    var v = octets.toDouble()
    var i = 0
    while (v >= 1024 && i < unites.lastIndex) {
        v /= 1024
        i++
    }
    return if (i == 0) "$octets ${unites[0]}" else String.format(Locale.getDefault(), "%.1f %s", v, unites[i])
}

fun libelleBadge(b: AudioBadge): String = when (b) {
    AudioBadge.HI_RES_LOSSLESS -> "Hi-Res Lossless"
    AudioBadge.LOSSLESS -> "Lossless"
    AudioBadge.DOLBY_ATMOS -> "Dolby Atmos"
    AudioBadge.DOLBY_AUDIO -> "Dolby Audio"
    AudioBadge.DTS_X -> "DTS:X"
    AudioBadge.DTS -> "DTS"
    AudioBadge.DSD -> "DSD"
    AudioBadge.MULTICANAL -> tr(R.string.badge_multichannel)
}
