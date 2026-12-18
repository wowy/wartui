import org.jetbrains.kotlin.gradle.dsl.JvmTarget

// The phone app.
plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.android.junit)
    alias(libs.plugins.compose.compiler)
}

val jvm = libs.versions.jvm.get()

/**
 * The workspace's release, `[workspace.package] version` in the root `Cargo.toml`, so one bump
 * moves every app (AGENTS.md § "Releasing"). A pre-release suffix is left off: it names a tag,
 * not another release of the app.
 */
val release: Triple<Int, Int, Int> =
    providers
        .fileContents(rootProject.layout.projectDirectory.file("../Cargo.toml"))
        .asText
        .get()
        .lineSequence()
        .map { it.trim() }
        .dropWhile { it != "[workspace.package]" }
        .drop(1)
        .takeWhile { !it.startsWith("[") }
        .firstNotNullOfOrNull { Regex("""^version\s*=\s*"(\d+)\.(\d+)\.(\d+)""").find(it) }
        ?.destructured
        ?.let { (major, minor, patch) -> Triple(major.toInt(), minor.toInt(), patch.toInt()) }
        ?: error("the root Cargo.toml names no [workspace.package] version")

/** The commit built, or `unknown` outside a checkout or without git. */
val gitCommit: String =
    try {
        val git =
            providers.exec {
                workingDir = rootProject.layout.projectDirectory.asFile
                commandLine("git", "rev-parse", "--short", "HEAD")
                isIgnoreExitValue = true
            }
        if (git.result.get().exitValue == 0) {
            git.standardOutput.asText
                .get()
                .trim()
        } else {
            "unknown"
        }
    } catch (failed: GradleException) {
        // No git to run.
        "unknown"
    }

/**
 * The release this build was made for, from `WARTUI_RELEASE_TAG`, which the release workflow sets
 * to the tag it builds, as it does for the host binaries. UPDATE fetches that release's firmware,
 * so a build with no tag, a local or a CI one, offers UPDATE locked: `this build names no release`.
 * A tag outside `[A-Za-z0-9._+-]` fails the build, so the Java literal it becomes stays sound.
 */
val releaseTag: String? =
    providers
        .environmentVariable("WARTUI_RELEASE_TAG")
        .orNull
        ?.takeIf { it.isNotBlank() }
        ?.also { tag ->
            require(Regex("[A-Za-z0-9._+-]+").matches(tag)) { "WARTUI_RELEASE_TAG is not a release tag: $tag" }
        }

android {
    namespace = "racing.deadbear.wartui"
    compileSdk {
        version =
            release(
                libs.versions.compileSdk
                    .get()
                    .toInt(),
            ) {
                minorApiLevel =
                    libs.versions.compileSdkMinor
                        .get()
                        .toInt()
            }
    }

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
        val (major, minor, patch) = release
        versionCode = major * 10000 + minor * 100 + patch
        versionName = "$major.$minor.$patch"
        buildConfigField("String", "GIT_COMMIT", "\"$gitCommit\"")
        buildConfigField("String", "RELEASE_TAG", releaseTag?.let { "\"$it\"" } ?: "null")
        buildConfigField("boolean", "BENCH", "false")
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    buildFeatures {
        compose = true
        // The build's version, commit and release tag, the Device tab's simulator in a debug build
        // only, and the bench build's tools.
        buildConfig = true
    }

    // One debug key for every machine and every CI run, so each debug APK updates the last in
    // place and an install keeps the app's captures. It is committed and public on purpose: its
    // password is Android's default and it signs debug builds only. A release-signed build (#539)
    // uses another key.
    signingConfigs {
        getByName("debug") {
            storeFile = file("debug.keystore")
            storePassword = "android"
            keyAlias = "androiddebugkey"
            keyPassword = "android"
        }
    }

    // A release ships a debug build, so `DEBUG` cannot keep a tool out of it. The bench build is the
    // debug build, signed with the same key so it updates the installed app in place, plus the
    // tools a bench of the Map tab reads, behind `BENCH`. No workflow builds it.
    buildTypes {
        create("bench") {
            initWith(getByName("debug"))
            buildConfigField("boolean", "BENCH", "true")
            // `:wartui-core` has no bench build type: its debug build is the one this matches.
            matchingFallbacks += listOf("debug")
        }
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

/**
 * Copies Dead Bear Racing's marker font and bear into a generated resource directory. They live
 * once, in the repository's `assets/DeadBearRacing`, outside the MIT license, and `android/` keeps
 * no copy. The copy is byte for byte: a resource that differed from its source would be a second
 * brand file to keep in step.
 */
@CacheableTask
abstract class BrandResources : DefaultTask() {
    @get:InputFile
    @get:PathSensitive(PathSensitivity.NONE)
    abstract val font: RegularFileProperty

    @get:InputFile
    @get:PathSensitive(PathSensitivity.NONE)
    abstract val bear: RegularFileProperty

    @get:OutputDirectory
    abstract val resources: DirectoryProperty

    @get:Inject
    abstract val files: FileSystemOperations

    @TaskAction
    fun copy() {
        files.sync {
            into(resources)
            from(font) {
                into("font")
                rename { "permanent_marker.ttf" }
            }
            from(bear) {
                into("drawable-nodpi")
                rename { "bear_line.png" }
            }
        }
    }
}

val brand = rootProject.layout.projectDirectory.dir("../assets/DeadBearRacing")

// The variant API adds the task's output to each variant's resources and runs it before they
// merge, so a clean checkout builds in one step.
androidComponents {
    onVariants { variant ->
        val copy =
            tasks.register<BrandResources>("${variant.name}BrandResources") {
                font.set(brand.file("fonts/PermanentMarker-Regular.ttf"))
                // The heavy-line export: the plain line is too thin to read at launcher size.
                bear.set(brand.file("logo/bear-white-line-icon.png"))
            }
        variant.sources.res?.addGeneratedSourceDirectory(copy, BrandResources::resources)
    }
}

dependencies {
    implementation(project(":wartui-core"))
    implementation(platform(libs.compose.bom))
    implementation(libs.compose.ui)
    implementation(libs.compose.foundation)
    implementation(libs.compose.runtime.retain)
    implementation(libs.compose.material3)
    implementation(libs.compose.ui.tooling.preview)
    implementation(libs.activity.compose)
    implementation(libs.lifecycle.viewmodel.compose)
    implementation(libs.lifecycle.runtime.compose)
    implementation(libs.navigation.compose)
    // The phone's own preferences, kept between runs.
    implementation(libs.datastore.preferences)
    // The Map tab's map, and the HTTP client it fetches street tiles through.
    implementation(libs.maplibre)
    implementation(libs.okhttp)
    // The FileProvider a share reads a capture through.
    implementation(libs.androidx.core)
    // What a preview renders through.
    debugImplementation(libs.compose.ui.tooling)
    // The activity Compose's test host launches, merged into a debug build's manifest.
    debugImplementation(libs.compose.ui.test.manifest)

    testImplementation(libs.jupiter.api)
    testImplementation(libs.jupiter.params)
    testImplementation(libs.coroutines.test)
    testImplementation(libs.mockito.core)
    testImplementation(libs.mockito.junit.jupiter)
    testImplementation(libs.mockito.kotlin)
    testRuntimeOnly(libs.jupiter.engine)

    // The emulator test is JUnit 5, as `:wartui-core`'s is, and drives Compose through the
    // `android-junit` plugin's extension rather than Compose's JUnit 4 rule.
    androidTestImplementation(platform(libs.compose.bom))
    androidTestImplementation(libs.jupiter.api)
    androidTestImplementation(libs.androidx.test.runner)
    androidTestImplementation(libs.android.test.compose)
    androidTestImplementation(libs.espresso.core)
    // The street keep's test serves its tiles from the device itself.
    androidTestImplementation(libs.mockwebserver)
    androidTestImplementation(libs.okhttp.tls)
}
