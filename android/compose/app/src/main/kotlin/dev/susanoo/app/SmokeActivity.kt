package dev.susanoo.app

import android.os.Bundle
import android.util.Log
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp

/**
 * The Compose launcher's first screen: a placeholder that proves the toolchain
 * works end to end (Kotlin, AGP, Compose, the Nix SDK) and that the packaged
 * APK really starts and draws on the emulator.
 *
 * It is deliberately not the launcher: it holds no state, starts no engine and
 * asks for no permission. The real library replaces it at the cutover, when
 * the legacy NativeActivity shell (android/app) is retired.
 */
class SmokeActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        Log.i(
            TAG,
            "smoke: onCreate applicationId=${BuildConfig.APPLICATION_ID} " +
                "version=${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE})",
        )
        setContent {
            MaterialTheme(colorScheme = darkColorScheme()) {
                SmokeScreen()
            }
        }
    }
}

@Composable
private fun SmokeScreen() {
    var taps by remember { mutableIntStateOf(0) }

    // One line in logcat per composition: the check reads it instead of
    // guessing from the picture.
    LaunchedEffect(Unit) {
        Log.i(TAG, "smoke: $SMOKE_ID composed, $SMOKE_VERSION")
    }

    Scaffold(modifier = Modifier.fillMaxSize()) { insets ->
        Surface(
            modifier =
                Modifier
                    .fillMaxSize()
                    .padding(insets)
                    .semantics { testTagsAsResourceId = true },
            color = MaterialTheme.colorScheme.background,
        ) {
            Column(
                modifier = Modifier.fillMaxSize().padding(24.dp).testTag("smoke-root"),
                verticalArrangement = Arrangement.Center,
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Text(
                    text = "SUSANOO",
                    style = MaterialTheme.typography.displayMedium,
                    modifier = Modifier.testTag("smoke-title"),
                )
                Text(
                    text = "Compose launcher smoke screen",
                    style = MaterialTheme.typography.titleMedium,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.padding(top = 8.dp, bottom = 24.dp).testTag("smoke-subtitle"),
                )
                Text(
                    text = SMOKE_VERSION,
                    style = MaterialTheme.typography.bodyMedium,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.testTag("smoke-build"),
                )
                Text(
                    text = "Placeholder only: no engine, no game library, no permissions.",
                    style = MaterialTheme.typography.bodySmall,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.padding(top = 4.dp, bottom = 24.dp).testTag("smoke-note"),
                )
                Button(
                    onClick = { taps += 1 },
                    modifier = Modifier.testTag("smoke-tap"),
                ) {
                    Text(if (taps == 0) "TAP ME" else "TAPPED $taps")
                }
            }
        }
    }
}

private const val TAG = "SusanooCompose"

private val SMOKE_ID: String = BuildConfig.APPLICATION_ID

private val SMOKE_VERSION: String =
    "$SMOKE_ID ${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE}), Compose smoke"
