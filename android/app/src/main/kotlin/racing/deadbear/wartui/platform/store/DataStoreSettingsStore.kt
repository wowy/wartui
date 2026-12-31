package racing.deadbear.wartui.platform.store

import androidx.datastore.core.DataStore
import androidx.datastore.core.handlers.ReplaceFileCorruptionHandler
import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.longPreferencesKey
import androidx.datastore.preferences.core.preferencesOf
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.datastore.preferences.core.stringSetPreferencesKey
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import racing.deadbear.wartui.appcore.AppLog
import racing.deadbear.wartui.core.SettingChange
import racing.deadbear.wartui.core.SettingsStore
import racing.deadbear.wartui.core.StoreFailure
import racing.deadbear.wartui.core.StoredValue
import java.io.File
import java.io.IOException

/** The key the binding keeps the excluded SSIDs under. */
private const val EXCLUDED_SSIDS = "excluded-ssids"

/**
 * The settings file at [file], read and written on [scope]. The application and the tests both
 * build the store here, so the tests run the app's wiring.
 *
 * A file that cannot be parsed is replaced, but never with an empty one: that would read as no
 * excluded SSIDs, and the next capture would record the networks the operator excluded. The
 * replacement holds text where the list belongs. The app core reads that as a list it cannot read,
 * at this launch and every later one, and locks what applies the list until the operator starts a
 * new one. The other settings are lost with the file, and read as their defaults.
 */
fun settingsDataStore(
    scope: CoroutineScope,
    file: () -> File,
): DataStore<Preferences> =
    PreferenceDataStoreFactory.create(
        corruptionHandler =
            ReplaceFileCorruptionHandler { preferencesOf(stringPreferencesKey(EXCLUDED_SSIDS) to "unreadable") },
        scope = scope,
        produceFile = file,
    )

/**
 * The binding's [SettingsStore]: each setting an entry of its own in [store].
 *
 * The binding's calls are synchronous and DataStore only suspends, so each call blocks its thread
 * with `runBlocking`, the one place main code does. The binding calls on its own threads, and on
 * an I/O thread as the settings open, never on the main thread. [store] works on its own scope, on
 * `Dispatchers.IO`'s pool rather than the calling thread, so the work a call waits for goes on.
 *
 * A failure's detail, and the line [log] takes for a read, name the step, the setting's key and
 * the exception's class, never a value or an exception's message. The binding drops a read's
 * detail, so a failed read is logged here. A [StoredValue] and a [SettingChange] print their
 * contents, so neither is ever logged.
 */
class DataStoreSettingsStore(
    private val store: DataStore<Preferences>,
    private val log: AppLog,
) : SettingsStore {
    /**
     * The entry named [key], whatever its type: asking for one type would fail on another, and the
     * library is given a value of the wrong kind as it is.
     */
    override fun get(key: String): StoredValue? {
        val saved =
            try {
                runBlocking { store.data.first() }
            } catch (e: IOException) {
                throw unread(key, e::class.simpleName)
            }
        val value =
            saved
                .asMap()
                .entries
                .firstOrNull { it.key.name == key }
                ?.value
        return when (value) {
            null -> null

            is Boolean -> StoredValue.Flag(value)

            is Long -> StoredValue.Number(value)

            is String -> StoredValue.Text(value)

            // DataStore keeps a set of strings in the order it was written, so the list keeps its own.
            is Set<*> -> StoredValue.Texts(value.map { it as String })

            else -> throw unread(key, "a ${value::class.simpleName} is no kind of setting")
        }
    }

    override fun save(changes: List<SettingChange>) {
        try {
            runBlocking {
                store.edit { saved ->
                    changes.forEach { (key, value) ->
                        when (value) {
                            // An entry goes by its name, whatever type it was saved as.
                            null -> saved.remove(stringPreferencesKey(key))

                            is StoredValue.Flag -> saved[booleanPreferencesKey(key)] = value.v1

                            is StoredValue.Number -> saved[longPreferencesKey(key)] = value.v1

                            is StoredValue.Text -> saved[stringPreferencesKey(key)] = value.v1

                            // In the list's order: `toSet` keeps the order it is given.
                            is StoredValue.Texts -> saved[stringSetPreferencesKey(key)] = value.v1.toSet()
                        }
                    }
                }
            }
        } catch (e: IOException) {
            throw StoreFailure.Failed("writing the settings: ${e::class.simpleName}")
        }
    }

    private fun unread(
        key: String,
        why: String?,
    ): StoreFailure {
        log.warn("reading $key failed: $why")
        return StoreFailure.Failed("reading $key: $why")
    }
}
