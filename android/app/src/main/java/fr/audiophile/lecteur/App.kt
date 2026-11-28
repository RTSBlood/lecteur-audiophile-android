package fr.audiophile.lecteur

import android.app.Application
import android.content.Context
import android.content.res.Configuration
import android.os.LocaleList
import fr.audiophile.lecteur.engine.Moteur
import java.util.Locale

/** Force la langue française pour toute l'application (y compris les
 *  textes fournis par les bibliothèques, comme la notification Media3). */
object Francais {
    val locale: Locale = Locale.FRANCE

    fun wrap(base: Context): Context {
        Locale.setDefault(locale)
        val cfg = Configuration(base.resources.configuration)
        cfg.setLocale(locale)
        cfg.setLocales(LocaleList(locale))
        return base.createConfigurationContext(cfg)
    }
}

class App : Application() {
    override fun attachBaseContext(base: Context) {
        super.attachBaseContext(Francais.wrap(base))
    }

    override fun onCreate() {
        super.onCreate()
        Moteur.init(this)
    }
}
