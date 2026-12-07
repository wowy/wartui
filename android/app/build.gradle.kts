import org.jetbrains.kotlin.gradle.dsl.JvmTarget

// The phone app.
plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.android.junit)
}

val jvm = libs.versions.jvm.get()

android {
    namespace = "racing.deadbear.wartui"
    compileSdk =
        libs.versions.compileSdk
            .get()
            .toInt()

    defaultConfig {
        applicationId = "racing.deadbear.wartui"
        minSdk =
            libs.versions.minSdk
                .get()
                .toInt()
        targetSdk =
            libs.versions.compileSdk
                .get()
                .toInt()
        versionCode = 1
        versionName = "1"
    }

    compileOptions {
        sourceCompatibility = JavaVersion.toVersion(jvm)
        targetCompatibility = JavaVersion.toVersion(jvm)
    }
}

kotlin {
    compilerOptions {
        jvmTarget = JvmTarget.fromTarget(jvm)
    }
}

dependencies {
    testImplementation(libs.jupiter.api)
    testRuntimeOnly(libs.jupiter.engine)
}
