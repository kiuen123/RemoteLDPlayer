-keepattributes *Annotation*, Signature
-keepclassmembers class kotlinx.serialization.json.** { *; }
-keepclasseswithmembers class com.myldremote.data.** {
    kotlinx.serialization.KSerializer serializer(...);
}
