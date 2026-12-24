# Flutter wrapper & embedding
-keep class io.flutter.app.** { *; }
-keep class io.flutter.plugin.** { *; }
-keep class io.flutter.util.** { *; }
-keep class io.flutter.view.** { *; }
-keep class io.flutter.** { *; }
-keep class io.flutter.plugins.** { *; }

# Kadr Studio Kotlin bridges & MethodChannel callbacks
-keep class com.kadr.studio.** { *; }

# Preserve JNI / flutter_rust_bridge native method bindings
-keepclasseswithmembernames,includedescriptorclasses class * {
    native <methods>;
}
-keep class com.sun.jna.** { *; }
-dontwarn com.sun.jna.**

# Kotlin metadata & coroutines
-keepattributes Signature,InnerClasses,EnclosingMethod,RuntimeVisibleAnnotations
-dontwarn kotlinx.coroutines.**

# Optional Flutter Play Store deferred components references
-dontwarn com.google.android.play.core.**
