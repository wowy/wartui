// AGP compiles Kotlin itself, and through 9.5 brings in Kotlin Gradle plugin 2.2.10 unless the
// build names another on its classpath, as this does.
buildscript {
    repositories {
        mavenCentral()
    }
    dependencies {
        classpath(libs.kgp)
    }
}

plugins {
    alias(libs.plugins.android.library) apply false
    alias(libs.plugins.android.application) apply false
    alias(libs.plugins.android.junit) apply false
    alias(libs.plugins.compose.compiler) apply false
}

// With no plugin applied here, the root project has no clean task of its own.
tasks.register<Delete>("clean") {
    delete(layout.buildDirectory)
}

// ktlint formats the hand-written Kotlin, on its defaults: this project's, its build scripts,
// and the binding's smoke test in `crates/wartui-ffi/smoke`. `generated/` is the packaging
// scripts' output.
// No module applies a Kotlin plugin for a ktlint plugin to attach to, so these run its CLI.
val ktlint = configurations.create("ktlint")

dependencies {
    ktlint(libs.ktlint.cli) {
        attributes { attribute(Bundling.BUNDLING_ATTRIBUTE, objects.named(Bundling.EXTERNAL)) }
    }
}

val kotlinSources =
    listOf(
        "android/**/src/**/*.kt",
        "android/**/*.kts",
        "crates/wartui-ffi/smoke/kotlin/**/*.kt",
        "!**/build/**",
        "!**/generated/**",
    )

fun JavaExec.ktlint(vararg flags: String) {
    group = LifecycleBasePlugin.VERIFICATION_GROUP
    classpath = ktlint
    mainClass.set("com.pinterest.ktlint.Main")
    // The repository, so one set of globs reaches the project and the smoke test.
    workingDir = rootDir.parentFile
    args(flags.toList() + kotlinSources)
}

tasks.register<JavaExec>("ktlintCheck") {
    description = "Check the Kotlin's format"
    ktlint()
}

tasks.register<JavaExec>("ktlintFormat") {
    description = "Format the Kotlin"
    // ktlint's formatter reads fields through `sun.misc.Unsafe`, which Java 24 and later warn of.
    if (JavaVersion.current() >= JavaVersion.VERSION_24) jvmArgs("--sun-misc-unsafe-memory-access=allow")
    ktlint("-F")
}
