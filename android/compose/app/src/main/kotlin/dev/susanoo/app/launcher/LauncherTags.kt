package dev.susanoo.app.launcher

/**
 * Stable test tags (`Modifier.testTag`), exposed as resource ids in the
 * Compose semantics tree (`testTagsAsResourceId`). Automated checks read the
 * screen through these names, so renaming one is a breaking change for them.
 * Per-game tags take the game's stable id (`GameEntry.id`) as the suffix.
 */
object LauncherTags {
    const val ROOT = "launcher-root"

    // Library
    const val LIBRARY_SCREEN = "library-screen"
    const val LIBRARY_MENU = "library-menu"
    const val LIBRARY_MENU_SHEET = "library-menu-sheet"
    const val TAB_LIBRARY = "library-tab-library"
    const val TAB_FAVORITES = "library-tab-favorites"
    const val SEARCH = "library-search"
    const val SEARCH_CLEAR = "library-search-clear"
    const val SORT = "library-sort"
    const val VIEW = "library-view"
    const val COUNT = "library-count"
    const val GAME_LIST = "library-games"
    const val LOADING = "library-loading"
    const val ERROR_PANEL = "library-error"
    const val ERROR_RETRY = "library-error-retry"
    const val EMPTY_TITLE = "library-empty-title"
    const val EMPTY_ACTION = "library-empty-action"
    const val EMPTY_ADD_FOLDER = "library-empty-add-folder"
    const val ERROR_SETTINGS = "library-error-settings"
    const val SCAN_PROGRESS = "library-scan-progress"
    const val ACCESS_BANNER = "storage-banner"
    const val ALLOW_ACCESS = "storage-allow-access"

    // Notices
    const val NOTICE = "launcher-notice"
    const val NOTICE_DISMISS = "launcher-notice-dismiss"

    // Menu sheet
    const val MENU_SCAN = "menu-scan"
    const val MENU_ADD_FOLDER = "menu-add-folder"
    const val MENU_SETTINGS = "menu-settings"
    const val MENU_CLOSE = "menu-close"
    const val MENU_SORT_PREFIX = "menu-sort-"
    const val MENU_VIEW_PREFIX = "menu-view-"

    // Folder picker
    const val PICKER_SCREEN = "picker-screen"
    const val PICKER_PATH = "picker-path"
    const val PICKER_CLOSE = "picker-close"
    const val PICKER_UP = "picker-up"
    const val PICKER_REFRESH = "picker-refresh"
    const val PICKER_SELECT = "picker-select"
    const val PICKER_CANCEL = "picker-cancel"
    const val PICKER_LIST = "picker-list"
    const val PICKER_ERROR = "picker-error"
    const val PICKER_FOLDER_PREFIX = "picker-folder-"

    // Settings
    const val SETTINGS_SCREEN = "settings-screen"
    const val SETTINGS_BACK = "settings-back"
    const val SETTINGS_ERROR = "settings-error"
    const val SETTINGS_LIST = "settings-list"
    const val SETTINGS_ADD_FOLDER = "settings-add-folder"
    // Former ON-SCREEN CONTROLS button; the inline section uses `pad-settings-*`
    // and the editor route is tagged `controls-screen`.
    const val SETTINGS_CONTROLS = "settings-on-screen-controls"

    // On-screen controls (the editor is dev.susanoo.app.controls.ControlsSettingsScreen)
    const val CONTROLS_SCREEN = "controls-screen"
    // The editor's own DONE is `pad-editor-done`; the launcher draws no BACK row.
    const val CONTROLS_BACK = "controls-back"
    const val CONTROLS_LOADING = "controls-loading"
    const val ROOT_PREFIX = "settings-root-"
    const val ROOT_REMOVE_PREFIX = "settings-root-remove-"
    const val SETTING_DEBUG = "setting-debug"
    const val SETTING_FPS = "setting-display-fps"
    const val SETTING_VSYNC = "setting-vsync"
    const val SETTING_ASPECT = "setting-fixed-aspect-ratio"
    const val SETTING_PIXEL_PERFECT = "setting-pixel-perfect"
    const val SETTING_SMOOTH = "setting-smooth-scaling"
    const val SETTING_AMBILIGHT = "setting-ambilight"
    const val SETTING_FULLSCREEN = "setting-fullscreen"
    const val SETTING_MUSIC = "setting-music"
    const val SETTING_EFFECTS = "setting-effects"
    const val SETTING_DEPTH = "setting-depth"
    // The old stepper tags stay declared for the tag contract; the sliders
    // expose setProgress and Increase/Decrease accessibility actions instead.
    const val SETTING_MUSIC_DOWN = "setting-music-down"
    const val SETTING_MUSIC_UP = "setting-music-up"
    const val SETTING_EFFECTS_DOWN = "setting-effects-down"
    const val SETTING_EFFECTS_UP = "setting-effects-up"
    const val SETTING_SOUNDFONT = "setting-soundfont"
    const val SETTING_SOUNDFONT_CLEAR = "setting-soundfont-clear"
    const val SETTING_DISPLAY_AUTO = "setting-display-auto"
    const val SETTING_DISPLAY_SINGLE = "setting-display-single"
    const val SETTING_DEPTH_DOWN = "setting-depth-down"
    const val SETTING_DEPTH_UP = "setting-depth-up"

    // Game cards (suffix: the game id)
    fun card(id: String) = "game-card-$id"
    fun play(id: String) = "game-play-$id"
    fun favorite(id: String) = "game-favorite-$id"
    fun earlier(id: String) = "game-earlier-$id"
    fun later(id: String) = "game-later-$id"
    fun remove(id: String) = "game-remove-$id"

    // The long-press menu of one game (suffix: the game id)
    fun gameMenu(id: String) = "game-menu-$id"
    fun run(id: String) = "game-run-$id"
    fun favoriteMenu(id: String) = "game-favorite-menu-$id"
}
