package dev.susanoo.app.data

import org.junit.Assert.assertEquals
import org.junit.Test

class LibraryViewTest {
    private val library = GameLibrary(
        listOf(
            GameEntry.of("/games/Zeta").copy(title = "Zeta", manualOrder = 0),
            GameEntry.of("/games/alfa").copy(title = "Alfa Fusion", favorite = true, lastPlayed = 100, manualOrder = 1),
            GameEntry.of("/games/Beta").copy(title = "", lastPlayed = 300, manualOrder = 2),
            GameEntry.of("/games/Gamma").copy(title = "Gamma", favorite = true, lastPlayed = 200, manualOrder = 3),
        ),
    )

    private fun titles(sort: LibrarySort, section: LibrarySection = LibrarySection.LIBRARY, search: String = "") =
        LibraryView.arrange(library, section, sort, search).map { it.displayTitle() }

    @Test
    fun titleOrdersIgnoreCaseAndUseTheFolderNameWhenTitleIsBlank() {
        assertEquals(listOf("Alfa Fusion", "Beta", "Gamma", "Zeta"), titles(LibrarySort.TITLE_ASC))
        assertEquals(listOf("Zeta", "Gamma", "Beta", "Alfa Fusion"), titles(LibrarySort.TITLE_DESC))
    }

    @Test
    fun recentlyPlayedPutsTheLatestFirstAndTheNeverPlayedLast() {
        assertEquals(listOf("Beta", "Gamma", "Alfa Fusion", "Zeta"), titles(LibrarySort.RECENTLY_PLAYED))
    }

    @Test
    fun manualOrderIsTheLibrarySequence() {
        assertEquals(listOf("Zeta", "Alfa Fusion", "Beta", "Gamma"), titles(LibrarySort.MANUAL))
    }

    @Test
    fun favouritesKeepOnlyTheFavourites() {
        assertEquals(listOf("Alfa Fusion", "Gamma"), titles(LibrarySort.TITLE_ASC, LibrarySection.FAVORITES))
    }

    @Test
    fun everyWordMustMatchTheTitleOrTheFolderName() {
        assertEquals(listOf("Alfa Fusion"), titles(LibrarySort.TITLE_ASC, search = "  FUSION  alfa "))
        assertEquals(listOf("Beta"), titles(LibrarySort.TITLE_ASC, search = "beta"))
        assertEquals(emptyList<String>(), titles(LibrarySort.TITLE_ASC, search = "fusion zeta"))
        assertEquals(4, titles(LibrarySort.TITLE_ASC, search = "   ").size)
    }

    @Test
    fun unknownKeysFallBackAsTheUiDoes() {
        assertEquals(LibrarySort.TITLE_ASC, LibrarySort.fromKey("nonsense"))
        assertEquals(LibrarySort.RECENTLY_PLAYED, LibrarySort.fromKey("recent"))
        assertEquals(LibraryLayout.GRID, LibraryLayout.fromKey("nonsense"))
        assertEquals(LibraryLayout.LIST, LibraryLayout.fromKey("list"))
        assertEquals(LibrarySection.FAVORITES, LibrarySection.fromKey("favorites"))
        assertEquals(LibrarySection.LIBRARY, LibrarySection.fromKey("x"))
    }
}
