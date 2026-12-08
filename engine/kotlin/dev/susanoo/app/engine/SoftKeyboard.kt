package dev.susanoo.app.engine

/**
 * The soft keyboard, as the host holds it: whether the player's input field
 * should be up now ([wanted]), and the one request that still has to be carried
 * out ([pending]).
 *
 * The engine's poll is one-shot: [ImeRequest.NONE] means "no new request" and
 * is never a hide. Only [ImeRequest.HIDE] hides; a SHOW makes the field wanted
 * until a HIDE, a leave of the game's input (pause, focus loss, Back) or the
 * player's own dismissal. [consumed] says the UI has carried the pending request
 * out, so it is not carried out twice.
 *
 * The input field exists (and so holds an input connection) only while
 * [wanted]. A keyboard that is not wanted is not attached, so a physical key
 * never wakes the IME, and a key pressed under the pause menu never opens it.
 */
class SoftKeyboard {
    var wanted: Boolean = false
        private set

    var pending: ImeRequest = ImeRequest.NONE
        private set

    /** The engine asked for something. NONE is no request and changes nothing. */
    fun engineRequest(request: ImeRequest) {
        when (request) {
            ImeRequest.NONE -> Unit
            ImeRequest.SHOW -> show()
            ImeRequest.HIDE -> hide()
        }
    }

    /** The player asked for the keyboard (the Extra Keys KEY, the panel's KEY). */
    fun toggle() {
        if (wanted) hide() else show()
    }

    /** The player or the game asked to hide it (the Back gesture, the engine's HIDE). */
    fun hide() {
        if (!wanted && pending == ImeRequest.NONE) return
        wanted = false
        pending = ImeRequest.HIDE
    }

    /** The input has to leave: pause, focus loss, leaving the game. Only what was up is taken down. */
    fun release() {
        if (!wanted) return
        wanted = false
        pending = ImeRequest.HIDE
    }

    private fun show() {
        wanted = true
        pending = ImeRequest.SHOW
    }

    /** The UI carried the pending request out. */
    fun consumed() {
        pending = ImeRequest.NONE
    }
}
