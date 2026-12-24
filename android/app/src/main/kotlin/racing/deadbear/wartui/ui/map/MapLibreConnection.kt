package racing.deadbear.wartui.ui.map

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.os.Handler
import android.os.Looper
import org.maplibre.android.MapLibre

/** [MapConnection] on MapLibre and Android's default network. MapLibre must be set up first. */
internal class MapLibreConnection(
    context: Context,
) : MapConnection {
    private val networks = context.getSystemService(ConnectivityManager::class.java)

    override fun tell(online: Boolean?) = MapLibre.setConnected(online)

    override fun network(): Long? = networks.activeNetwork?.networkHandle

    override fun watch(changed: (Long?) -> Unit): AutoCloseable {
        val callback =
            object : ConnectivityManager.NetworkCallback() {
                override fun onAvailable(network: Network) = changed(network.networkHandle)

                override fun onLost(network: Network) = changed(null)
            }
        networks.registerDefaultNetworkCallback(callback, Handler(Looper.getMainLooper()))
        return AutoCloseable { networks.unregisterNetworkCallback(callback) }
    }
}
