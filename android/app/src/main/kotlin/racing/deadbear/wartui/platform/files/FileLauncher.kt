package racing.deadbear.wartui.platform.files

/**
 * Files leaving the phone: the system's share sheet, or a place the operator picks to save them.
 * The paths are the app core's, inside the captures directory, so a ViewModel hands them over as
 * they come and builds no `Uri`, which a JVM test cannot.
 */
interface FileLauncher {
    /** Opens the system share sheet over [files]; false when no app can take them. */
    suspend fun share(files: SharedFiles): Boolean

    /** Asks where to save [files], then copies them there. */
    suspend fun save(files: SharedFiles): SaveResult
}

/** Files to share or save: absolute [paths], and the [mime] type the app core gives them. */
data class SharedFiles(
    val paths: List<String>,
    val mime: String,
)

/** What a save came to. The screen words it; a failure's reason goes to the log alone. */
sealed interface SaveResult {
    /** [count] files were copied. */
    data class Saved(
        val count: Int,
    ) : SaveResult

    /** The operator closed the picker. */
    data object Canceled : SaveResult

    /** A file could not be written where the operator picked. */
    data object Failed : SaveResult
}
