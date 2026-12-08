package dev.susanoo.app.launcher

import dev.susanoo.app.data.GameEntry
import dev.susanoo.app.data.GameLibrary
import dev.susanoo.app.data.LibrarySection
import dev.susanoo.app.data.MergeReport
import dev.susanoo.app.data.ScanIssue
import dev.susanoo.app.data.ScanReport
import dev.susanoo.app.data.Settings
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Test

class LauncherRulesTest {
    @Test
    fun aScanRootIsAddedOnceAndRemoved() {
        val once = LauncherRules.withScanRoot(Settings(), "/storage/Games")
        assertEquals(listOf("/storage/Games"), once.scanRoots)
        assertSame(once, LauncherRules.withScanRoot(once, "/storage/Games"))
        assertEquals(emptyList<String>(), LauncherRules.withoutScanRoot(once, "/storage/Games").scanRoots)
    }

    @Test
    fun depthStaysInItsRange() {
        assertEquals(1, LauncherRules.stepDepth(1, -1))
        assertEquals(8, LauncherRules.stepDepth(8, 1))
        assertEquals(5, LauncherRules.stepDepth(4, 1))
    }

    @Test
    fun volumeMovesInTensAndStaysWithin0To100() {
        assertEquals(0, LauncherRules.stepVolume(5, -1))
        assertEquals(100, LauncherRules.stepVolume(95, 1))
        assertEquals(60, LauncherRules.stepVolume(50, 1))
    }

    @Test
    fun swapExchangesTwoIdsOnly() {
        assertEquals(listOf("c", "b", "a"), LauncherRules.swapOrder(listOf("a", "b", "c"), "a", "c"))
        assertEquals(listOf("a", "b"), LauncherRules.swapOrder(listOf("a", "b"), "a", "missing"))
    }

    @Test
    fun emptyReasonsExplainWhatIsMissing() {
        val empty = GameLibrary()
        val one = GameLibrary(listOf(GameEntry.of("/games/Alpha")))
        assertEquals(
            EmptyReason.NO_STORAGE_ACCESS,
            LauncherRules.emptyReason(empty, LibrarySection.LIBRARY, "", storageAccess = false, shownCount = 0),
        )
        assertEquals(
            EmptyReason.LIBRARY_EMPTY,
            LauncherRules.emptyReason(empty, LibrarySection.LIBRARY, "", storageAccess = true, shownCount = 0),
        )
        assertEquals(
            EmptyReason.NO_FAVORITES,
            LauncherRules.emptyReason(one, LibrarySection.FAVORITES, "", storageAccess = true, shownCount = 0),
        )
        assertEquals(
            EmptyReason.NO_MATCHES,
            LauncherRules.emptyReason(one, LibrarySection.LIBRARY, "zzz", storageAccess = true, shownCount = 0),
        )
        assertEquals(
            null,
            LauncherRules.emptyReason(one, LibrarySection.LIBRARY, "", storageAccess = true, shownCount = 1),
        )
    }

    @Test
    fun aScanSummaryCountsEverything() {
        val report = ScanReport(
            merge = MergeReport(added = 2, updated = 1, unchanged = 3, removed = 0),
            issues = listOf(ScanIssue("/x", "denied")),
            roots = listOf("/storage/emulated/0"),
            library = GameLibrary(),
        )
        assertEquals(
            "Scan finished: 2 added, 1 updated, 3 unchanged, 0 removed. 1 folder(s) could not be read.",
            LauncherRules.describeScan(report),
        )
    }

    @Test
    fun aSessionKeepsSectionSearchAndScroll() {
        val session = LauncherRules.sessionOf(LibrarySection.FAVORITES, "zel", 7)
        assertEquals("favorites", session.section)
        assertEquals("zel", session.search)
        assertEquals(7f, session.scroll, 0f)
        assertEquals(null, session.launch)
    }
}
