// The smoke test's own build, run by `../run.sh` with `android/`'s Gradle wrapper. It is apart from
// `android/` because configuring that build needs the Android SDK, and this needs only a JDK. The
// versions are `android/`'s catalog, and `gradle/verification-metadata.xml` links to its checksums.

dependencyResolutionManagement {
    repositoriesMode = RepositoriesMode.FAIL_ON_PROJECT_REPOS
    repositories {
        mavenCentral()
    }
    versionCatalogs {
        create("libs") {
            from(files("../../../../android/gradle/libs.versions.toml"))
        }
    }
}

rootProject.name = "wartui-smoke"
