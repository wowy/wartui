package racing.deadbear.wartui.terminal

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test

class EnvironmentTest {
    private val places =
        Places(
            nativeLibraryDir = "/data/app/x/lib/arm64",
            filesDir = "/data/user/0/app/files",
            cacheDir = "/data/user/0/app/cache",
            externalFilesDir = "/storage/emulated/0/Android/data/app/files",
        )
    private val inherited =
        mapOf(
            "PATH" to "/product/bin:/system/bin",
            "ANDROID_ROOT" to "/system",
            "ANDROID_TZDATA_ROOT" to "/apex/com.android.tzdata",
            "ANDROID_SOCKET_zygote" to "26",
            "CLASSPATH" to "/system/framework/x.jar",
        )

    @Test
    fun environment_names_binary_in_native_library_dir_when_built() {
        val launch = Environment.launch(places, inherited, null)

        // The shell's `wartui` function runs this path: Android runs a program from no other.
        assertTrue("WARTUI_BIN=/data/app/x/lib/arm64/libwartui.so" in launch.env)
        assertEquals("/system/bin/sh", launch.program)
        assertEquals(listOf("sh"), launch.args)
        assertTrue("ENV=/data/user/0/app/files/shrc" in launch.env)
    }

    @Test
    fun environment_keeps_home_and_tmpdir_in_app_storage_when_built() {
        val launch = Environment.launch(places, inherited, null)

        assertTrue("HOME=/data/user/0/app/files/home" in launch.env)
        assertTrue("TMPDIR=/data/user/0/app/cache/tmp" in launch.env)
        // A capture lands where `adb pull` reaches it.
        assertEquals("/storage/emulated/0/Android/data/app/files", launch.cwd)
        assertEquals(
            listOf(
                "/data/user/0/app/files/home",
                "/data/user/0/app/cache/tmp",
                "/storage/emulated/0/Android/data/app/files",
            ),
            Environment.directories(places),
        )
    }

    @Test
    fun environment_names_app_socket_in_private_storage_when_built() {
        val launch = Environment.launch(places, inherited, null)

        // The binary connects back to it for the USB device.
        assertTrue("WARTUI_APP_SOCKET=/data/user/0/app/files/app.sock" in launch.env)
    }

    @Test
    fun environment_runs_binary_directly_when_command_is_given() {
        val launch = Environment.launch(places, inherited, listOf("--sim", "3"))

        assertEquals("/data/app/x/lib/arm64/libwartui.so", launch.program)
        assertEquals(listOf("wartui", "--sim", "3"), launch.args)
    }

    @Test
    fun environment_keeps_only_path_and_android_directories_when_app_has_others() {
        val launch = Environment.launch(places, inherited, null)

        assertTrue("PATH=/product/bin:/system/bin" in launch.env)
        assertTrue("ANDROID_ROOT=/system" in launch.env)
        assertTrue("ANDROID_TZDATA_ROOT=/apex/com.android.tzdata" in launch.env)
        assertFalse(launch.env.any { it.startsWith("CLASSPATH=") })
        // A descriptor number of the app's names nothing in the child.
        assertFalse(launch.env.any { it.startsWith("ANDROID_SOCKET_") })
    }

    @Test
    fun environment_names_system_path_when_app_has_none() {
        val launch = Environment.launch(places, emptyMap(), null)

        assertTrue("PATH=/system/bin" in launch.env)
    }

    @Test
    fun environment_defines_wartui_over_the_binary_when_shell_reads_its_rc() {
        assertEquals("wartui() { \"\$WARTUI_BIN\" \"\$@\"; }\nPS1='\$ '\n", Environment.RC)
    }
}
