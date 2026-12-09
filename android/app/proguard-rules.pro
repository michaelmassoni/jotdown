# JNA and the UniFFI bindings are reached through reflection.
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-keep class uniffi.** { *; }
-dontwarn java.awt.**
# JNI entry points (ffi/src/jni.rs) are found by class and method name.
-keepclasseswithmembernames class * { native <methods>; }
