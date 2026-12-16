// Two modules. `wartui-core` is the Android library over `wartui-ffi`, whose release AAR an app
// depends on: `crates/wartui-ffi/package/build.sh android` fills its generated sources and runs
// this build. `app` is the phone app.

pluginManagement {
    repositories {
        // Google is asked only for its own groups. Gradle asks a repository again a day after it
        // last answered "missing", and a failed request on an earlier repository fails the build
        // rather than falling through to the next, so an unfiltered Google fails a CI run for
        // anything Maven Central hosts whenever dl.google.com errs.
        google {
            content {
                includeGroupAndSubgroups("androidx")
                includeGroupAndSubgroups("com.android")
                includeGroupAndSubgroups("com.google.android")
            }
        }
        mavenCentral()
    }
}

dependencyResolutionManagement {
    repositoriesMode = RepositoriesMode.FAIL_ON_PROJECT_REPOS
    repositories {
        google {
            content {
                includeGroupAndSubgroups("androidx")
                includeGroupAndSubgroups("com.android")
                includeGroupAndSubgroups("com.google.android")
            }
        }
        mavenCentral()
    }
}

rootProject.name = "wartui-android"
include(":wartui-core")
include(":app")
