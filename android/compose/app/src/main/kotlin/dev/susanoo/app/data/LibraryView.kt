package dev.susanoo.app.data

import java.util.Locale

/** The library's sections (`library::Section` in the UI): all games, or the favourites. */
enum class LibrarySection(val key: String) {
    LIBRARY("library"),
    FAVORITES("favorites");

    companion object {
        /** Unknown names are [LIBRARY], as the UI does. */
        fun fromKey(key: String): LibrarySection = values().firstOrNull { it.key == key } ?: LIBRARY
    }
}

/** The order the library shows games in (`SortMode` in the UI). The keys are stored in settings. */
enum class LibrarySort(val key: String, val label: String) {
    TITLE_ASC("title_asc", "Title A-Z"),
    TITLE_DESC("title_desc", "Title Z-A"),
    RECENTLY_PLAYED("recent", "Recently played"),
    /** The library's own sequence; move buttons are shown only here. */
    MANUAL("manual", "Manual order");

    companion object {
        /** Unknown names are [TITLE_ASC], as the UI does. */
        fun fromKey(key: String): LibrarySort = values().firstOrNull { it.key == key } ?: TITLE_ASC
    }
}

/** How the games are laid out (`ViewMode` in the UI). The keys are stored in settings. */
enum class LibraryLayout(val key: String) {
    GRID("grid"),
    LIST("list");

    companion object {
        /** Unknown names are [GRID], as the UI does. */
        fun fromKey(key: String): LibraryLayout = values().firstOrNull { it.key == key } ?: GRID
    }
}

/**
 * The games a screen shows, in the order it shows them. Pure: no I/O, so the
 * UI can call it on every recomposition.
 */
object LibraryView {
    /**
     * Mirrors the UI's `filtered()`: the section (favourites keeps only the
     * favourites), then the search, then the sort.
     *
     * - [search] is split on whitespace; every word must occur, case-insensitively,
     *   in the display title or in the folder name. No words matches everything.
     * - Sorting is stable, so equal titles keep the library's order.
     * - [LibrarySort.RECENTLY_PLAYED] puts the most recent first and the games never
     *   played last, in library order.
     * - [LibrarySort.MANUAL] keeps the library's sequence.
     */
    fun arrange(
        library: GameLibrary,
        section: LibrarySection,
        sort: LibrarySort,
        search: String,
    ): List<GameEntry> {
        val words = search.trim().split(Regex("\\s+")).filter { it.isNotEmpty() }.map { it.lowercase(Locale.ROOT) }
        val shown = library.games
            .filter { section == LibrarySection.LIBRARY || it.favorite }
            .filter { matches(it, words) }
        return when (sort) {
            LibrarySort.TITLE_ASC -> shown.sortedBy { it.displayTitle().lowercase(Locale.ROOT) }
            LibrarySort.TITLE_DESC -> shown.sortedByDescending { it.displayTitle().lowercase(Locale.ROOT) }
            LibrarySort.RECENTLY_PLAYED -> shown.sortedWith(
                compareBy<GameEntry> { it.lastPlayed == null }.thenByDescending { it.lastPlayed ?: 0L },
            )
            LibrarySort.MANUAL -> shown
        }
    }

    /** Whether a game matches every search word (`matches_search` in the UI). */
    fun matches(game: GameEntry, words: List<String>): Boolean {
        if (words.isEmpty()) return true
        val folder = java.io.File(game.path).name.lowercase(Locale.ROOT)
        val haystack = "${game.displayTitle().lowercase(Locale.ROOT)} $folder"
        return words.all { haystack.contains(it) }
    }
}
