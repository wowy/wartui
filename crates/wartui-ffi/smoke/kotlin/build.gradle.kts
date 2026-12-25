import org.jetbrains.kotlin.gradle.dsl.JvmTarget
import org.jetbrains.kotlin.gradle.dsl.KotlinJvmProjectExtension

// The Kotlin plugin comes from the catalog's `kgp`, as in `android/`, rather than a `plugins` block,
// whose marker artifact `android/`'s checksums would not hold.
buildscript {
    repositories {
        mavenCentral()
    }
    dependencies {
        classpath(libs.kgp)
    }
}

apply(plugin = "org.jetbrains.kotlin.jvm")

// `run.sh` names both: where everything built goes, the generated binding included, and the
// directory of the library under test.
val out = file(providers.gradleProperty("smoke.out").get())
val library = file(providers.gradleProperty("smoke.library").get())
val jvm = libs.versions.jvm.get()

layout.buildDirectory = out.resolve("kotlin-build")

configure<JavaPluginExtension> {
    sourceCompatibility = JavaVersion.toVersion(jvm)
    targetCompatibility = JavaVersion.toVersion(jvm)
}

configure<KotlinJvmProjectExtension> {
    sourceSets.named("main") {
        kotlin.srcDir(out.resolve("kotlin"))
    }
    compilerOptions {
        jvmTarget = JvmTarget.fromTarget(jvm)
        // The generated binding has warnings of its own.
        suppressWarnings = true
    }
}

dependencies {
    "implementation"(libs.jna)
    "implementation"(libs.coroutines)
}

val main = the<SourceSetContainer>()["main"]

tasks.register<JavaExec>("run") {
    description = "Run the smoke test against the library"
    classpath = main.runtimeClasspath
    mainClass = "SmokeKt"
    systemProperty("jna.library.path", library.path)
    workingDir = out
    // `run.sh` reports a pass only when this file is there.
    val passed = out.resolve("kotlin-passed")
    doLast { passed.writeText("") }
}
