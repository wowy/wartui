package racing.deadbear.wartui

import android.graphics.Color
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.ui.Modifier
import racing.deadbear.wartui.ui.kit.Gallery
import racing.deadbear.wartui.ui.theme.WartuiTheme

/** The app's one activity. A debug build shows the kit's gallery until the app's screens arrive. */
class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        // The app is dark whatever the system's mode, so its bars keep light icons.
        val bars = SystemBarStyle.dark(Color.TRANSPARENT)
        enableEdgeToEdge(statusBarStyle = bars, navigationBarStyle = bars)
        super.onCreate(savedInstanceState)
        setContent {
            WartuiTheme {
                Box(modifier = Modifier.fillMaxSize().background(WartuiTheme.colors.ground)) {
                    if (BuildConfig.DEBUG) Gallery(modifier = Modifier.safeDrawingPadding())
                }
            }
        }
    }
}
