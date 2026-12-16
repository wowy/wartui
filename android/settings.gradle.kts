// Two modules. `wartui-core` is the Android library over `wartui-ffi`, whose release AAR an app
// depends on: `crates/wartui-ffi/package/build.sh android` fills its generated sources and runs
// this build. `app` is the phone app.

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
    }
}

rootProject.name = "wartui-android"
include(":wartui-core")
include(":app")
