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
    compileSdk =
        libs.versions.compileSdk
            .get()
            .toInt()

    defaultConfig {
        applicationId = "racing.deadbear.wartui.terminal"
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
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        // The ABIs `build.sh` built the binary for this time, read from where it left them.
        // Termux's library comes for four, and a phone that picked one with no binary beside it
        // would install a terminal that has no wartui. With nothing built yet, as when only the
        // unit tests run, the two it can build.
        ndk {
            val built =
                layout.projectDirectory
                    .dir("generated/jniLibs")
                    .asFile
                    .listFiles { it.isDirectory }
            abiFilters += built?.map { it.name }?.takeIf { it.isNotEmpty() } ?: listOf("arm64-v8a", "x86_64")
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

// The packaging scripts write `generated/`, so clean removes it with `build/`.
tasks.named<Delete>("clean") {
    delete(layout.projectDirectory.dir("generated"))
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
