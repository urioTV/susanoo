package dev.susanoo.app.display

import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.LifecycleRegistry
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.ViewModelStoreOwner
import androidx.savedstate.SavedStateRegistry
import androidx.savedstate.SavedStateRegistryController
import androidx.savedstate.SavedStateRegistryOwner

/**
 * The lifecycle, saved-state and view-model owners a Compose tree needs when it
 * is hosted outside an `Activity`, such as in a `Presentation` (a `Dialog`
 * window on another display).
 *
 * A `ComponentActivity` supplies all three; a `Presentation` supplies none, and
 * a `ComposeView` without them throws when it is attached. This object is the
 * stand-in, moved through the same events an activity's window goes through:
 * created when the presentation is created, started and resumed when it is
 * shown, paused and stopped when it is hidden, destroyed when it is released.
 * `ComposeView` uses `DisposeOnViewTreeLifecycleDestroyed`, so its composition
 * is disposed at [destroy] and nothing is left composing into a dead window.
 *
 * Main thread only (the lifecycle registry enforces it).
 */
internal class PresentationOwner :
    LifecycleOwner,
    SavedStateRegistryOwner,
    ViewModelStoreOwner {
    private val registry = LifecycleRegistry(this)
    private val savedState = SavedStateRegistryController.create(this)
    private val store = ViewModelStore()

    override val lifecycle: Lifecycle
        get() = registry

    override val savedStateRegistry: SavedStateRegistry
        get() = savedState.savedStateRegistry

    override val viewModelStore: ViewModelStore
        get() = store

    /** The presentation was created. Nothing is restored: a panel has no state of its own. */
    fun create() {
        if (registry.currentState != Lifecycle.State.INITIALIZED) return
        savedState.performAttach()
        savedState.performRestore(null)
        registry.handleLifecycleEvent(Lifecycle.Event.ON_CREATE)
    }

    /** The presentation is shown: started and resumed. */
    fun start() {
        if (registry.currentState == Lifecycle.State.CREATED) {
            registry.handleLifecycleEvent(Lifecycle.Event.ON_START)
            registry.handleLifecycleEvent(Lifecycle.Event.ON_RESUME)
        }
    }

    /** The presentation is hidden: paused and stopped, but not destroyed. */
    fun stop() {
        if (registry.currentState == Lifecycle.State.RESUMED) {
            registry.handleLifecycleEvent(Lifecycle.Event.ON_PAUSE)
        }
        if (registry.currentState == Lifecycle.State.STARTED) {
            registry.handleLifecycleEvent(Lifecycle.Event.ON_STOP)
        }
    }

    /** The presentation is released for good. Idempotent. */
    fun destroy() {
        stop()
        if (registry.currentState == Lifecycle.State.CREATED) {
            registry.handleLifecycleEvent(Lifecycle.Event.ON_DESTROY)
        }
        store.clear()
    }
}
