// Two modules. `wartui-core` is the Android library over `wartui-ffi`, whose release AAR an app
// depends on: `../package/build.sh android` fills its generated sources and runs this build.
// `wartui-terminal` is the terminal app, the `wartui` binary on a terminal widget:
// `tools/android/build.sh` places the binary and runs this build.

pluginManagement {
    repositories {
        google()
        mavenCentral()
    }
}

dependencyResolutionManagement {
    repositoriesMode = RepositoriesMode.FAIL_ON_PROJECT_REPOS
    repositories {
        google()
        mavenCentral()
        // Termux publishes its terminal widget here and nowhere else. This build asks JitPack for
        // that one group, and asks no other repository for it.
        exclusiveContent {
            forRepository { maven("https://jitpack.io") }
            filter { includeGroup("com.github.termux.termux-app") }
        }
    }
}

rootProject.name = "wartui-android"
include(":wartui-core")
include(":wartui-terminal")
