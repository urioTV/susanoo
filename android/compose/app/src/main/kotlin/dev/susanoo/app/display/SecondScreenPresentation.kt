package dev.susanoo.app.display

import android.app.Presentation
import android.content.Context
import android.os.Bundle
import android.view.Display
import android.view.ViewGroup
import android.view.ViewTreeObserver
import android.view.WindowManager
import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.ComposeView
import androidx.compose.ui.platform.ViewCompositionStrategy
import androidx.lifecycle.setViewTreeLifecycleOwner
import androidx.lifecycle.setViewTreeViewModelStoreOwner
import androidx.savedstate.setViewTreeSavedStateRegistryOwner

/**
 * One `Presentation` on a non-default display, hosting a Compose tree.
 *
 * The window is the platform's: `TYPE_PRESENTATION`, created not focusable so
 * the physical pad keeps the focus in the game's window. Its content is
 * [content], composed into a [ComposeView] whose owners come from
 * [PresentationOwner] (set on the decor view, where Compose looks for them).
 *
 * [onFirstFrame] runs once, at the first pre-draw of that view tree: the panel
 * counts as live only after it has something to show. [onDismissedByPlatform]
 * runs when the system dismisses the window on its own. Failures are not caught
 * here; [show] throws what the platform throws and the adapter decides.
 *
 * Nothing in this class touches the main window or the engine. It is created
 * and released by [SecondScreenController] on the main thread.
 */
internal class SecondScreenPresentation(
    context: Context,
    display: Display,
    private val content: @Composable () -> Unit,
    private val onFirstFrame: () -> Unit,
    private val onDismissedByPlatform: () -> Unit,
) : Presentation(context, display) {
    private val owner = PresentationOwner()
    private var view: ComposeView? = null
    private var released = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val window = window ?: return
        // The physical pad keeps the focus: a presentation that could take it
        // would swallow the pad's keys while the player uses the panel. Same
        // flags SecondaryPanel.java set.
        window.addFlags(WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)

        owner.create()
        setOnDismissListener {
            // The platform took the window (display removed, activity gone).
            // A dismissal that release() asked for is not news.
            if (!released) onDismissedByPlatform()
        }
        // Compose finds its owners by walking up from the ComposeView, so they
        // are set on the decor, which is above every view set below.
        val decor = window.decorView
        decor.setViewTreeLifecycleOwner(owner)
        decor.setViewTreeSavedStateRegistryOwner(owner)
        decor.setViewTreeViewModelStoreOwner(owner)

        val compose =
            ComposeView(context).apply {
                setViewCompositionStrategy(ViewCompositionStrategy.DisposeOnViewTreeLifecycleDestroyed)
                setContent { content() }
            }
        view = compose
        setContentView(
            compose,
            ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT,
            ),
        )
        compose.viewTreeObserver.addOnPreDrawListener(
            object : ViewTreeObserver.OnPreDrawListener {
                override fun onPreDraw(): Boolean {
                    compose.viewTreeObserver.removeOnPreDrawListener(this)
                    onFirstFrame()
                    return true
                }
            },
        )
    }

    override fun onStart() {
        super.onStart()
        owner.start()
    }

    override fun onStop() {
        owner.stop()
        super.onStop()
    }

    /**
     * Takes the presentation down and destroys its lifecycle. Safe to call more
     * than once; a window the system already removed is not an error.
     */
    fun release() {
        released = true
        try {
            if (isShowing) dismiss()
        } catch (_: RuntimeException) {
            // The window is gone already (its display was removed); nothing to undo.
        }
        owner.destroy()
        view = null
    }
}
