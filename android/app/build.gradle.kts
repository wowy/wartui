import org.jetbrains.kotlin.gradle.dsl.JvmTarget

// The phone app.
plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.android.junit)
    alias(libs.plugins.compose.compiler)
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

    buildFeatures {
        compose = true
        // `MainActivity` shows the kit's gallery in a debug build only.
        buildConfig = true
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
    implementation(platform(libs.compose.bom))
    implementation(libs.compose.ui)
    implementation(libs.compose.foundation)
    implementation(libs.compose.material3)
    implementation(libs.compose.ui.tooling.preview)
    implementation(libs.activity.compose)
    implementation(libs.lifecycle.viewmodel.compose)
    implementation(libs.lifecycle.runtime.compose)
    implementation(libs.navigation.compose)
    // What a preview renders through.
    debugImplementation(libs.compose.ui.tooling)

    testImplementation(libs.jupiter.api)
    testRuntimeOnly(libs.jupiter.engine)
}
