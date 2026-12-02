import org.jetbrains.kotlin.gradle.dsl.JvmTarget

// The terminal app: the `wartui` binary, laid under `generated/jniLibs` by
// `tools/android/build.sh`, on Termux's terminal widget. Git ignores `generated/`.
plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.android.junit)
}

val jvm = libs.versions.jvm.get()

android {
    namespace = "racing.deadbear.wartui.terminal"
    compileSdk = libs.versions.compileSdk.get().toInt()

    defaultConfig {
        applicationId = "racing.deadbear.wartui.terminal"
        minSdk = libs.versions.minSdk.get().toInt()
        targetSdk = libs.versions.compileSdk.get().toInt()
        versionCode = 1
        versionName = "1"
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        // The ABIs `build.sh` builds the binary for. Termux's library comes for two more, and a
        // phone that picked one of those would find no binary beside it.
        ndk {
            abiFilters += listOf("arm64-v8a", "x86_64")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.toVersion(jvm)
        targetCompatibility = JavaVersion.toVersion(jvm)
    }

    packaging {
        jniLibs {
            // Android runs a program only from the directory it extracts an app's libraries to,
            // and extracts them only when they are packaged this way.
            useLegacyPackaging = true
            // `build.sh` strips the binary with the NDK that linked it, and Termux's library comes
            // stripped; this build needs no NDK.
            keepDebugSymbols += "**/libwartui.so"
            keepDebugSymbols += "**/libtermux.so"
        }
    }

    sourceSets.named("main") {
        jniLibs.directories += "generated/jniLibs"
    }
}

// The app socket's records are tested against the samples the binary's own test reads.
val records = rootProject.file("../../wartui/tests/app_socket_records.txt")

tasks.withType<Test>().configureEach {
    inputs.file(records)
    systemProperty("wartui.records", records.path)
}

kotlin {
    compilerOptions {
        jvmTarget = JvmTarget.fromTarget(jvm)
    }
}

dependencies {
    // Brings `terminal-emulator`, the session and its pty, with it.
    implementation(libs.terminal.view)

    testImplementation(libs.jupiter.api)
    testRuntimeOnly(libs.jupiter.engine)

    // JUnit 5 on the device, as `wartui-core`'s test is.
    androidTestImplementation(libs.jupiter.api)
    androidTestImplementation(libs.androidx.test.runner)
}
