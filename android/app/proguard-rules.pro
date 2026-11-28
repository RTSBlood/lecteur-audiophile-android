# JNA et liaisons uniffi : accès par réflexion depuis le code natif.
-keep class com.sun.jna.** { *; }
-keepclassmembers class * extends com.sun.jna.** { public *; }
-keep class fr.audiophile.lecteur.core.** { *; }
-dontwarn java.awt.**
-dontwarn com.sun.jna.**

# Media3
-keep class androidx.media3.session.** { *; }
