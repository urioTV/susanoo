package dev.susanoo.app.data

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/** Which image stands for a game, the sampling maths, and the cache's reuse rule. */
class CoverFinderTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val big = ByteArray(9 * 1024)

    @Test
    fun aTitleScreenBeatsAPictureWhateverItsName() {
        val game = game()
        image(game, "Graphics/Pictures/title.png")
        image(game, "Graphics/Titles/other.png")

        assertEquals(listOf("Graphics/Titles/other.png", "Graphics/Pictures/title.png"), names(game))
    }

    @Test
    fun withinAFolderTitleThenLogoThenCoverThenTheRest() {
        val game = game()
        image(game, "Graphics/Titles/zzz.png")
        image(game, "Graphics/Titles/cover_art.png")
        image(game, "Graphics/Titles/logo.png")
        image(game, "Graphics/Titles/title_big.png")

        assertEquals(
            listOf(
                "Graphics/Titles/title_big.png",
                "Graphics/Titles/logo.png",
                "Graphics/Titles/cover_art.png",
                "Graphics/Titles/zzz.png",
            ),
            names(game),
        )
    }

    @Test
    fun pngBeatsOtherFormatsAndExtensionsAreCaseInsensitive() {
        val game = game()
        image(game, "Graphics/Titles/title.jpg")
        image(game, "Graphics/Titles/TITLE.PNG")
        image(game, "Graphics/Titles/title.gif")

        assertEquals(listOf("Graphics/Titles/TITLE.PNG", "Graphics/Titles/title.jpg"), names(game))
    }

    @Test
    fun aLargerFileWinsATie() {
        val game = game()
        File(game, "Graphics/Titles").mkdirs()
        File(game, "Graphics/Titles/a.png").writeBytes(ByteArray(9 * 1024))
        File(game, "Graphics/Titles/b.png").writeBytes(ByteArray(40 * 1024))

        assertEquals(listOf("Graphics/Titles/b.png", "Graphics/Titles/a.png"), names(game))
    }

    @Test
    fun tinyFilesLoseToAnyLargerCandidateButStillCountWhenAlone() {
        val game = game()
        File(game, "Graphics/Titles").mkdirs()
        File(game, "Graphics/Titles/title.png").writeBytes(ByteArray(300))
        image(game, "Graphics/System/Window.png")

        assertEquals(listOf("Graphics/System/Window.png"), names(game))

        val alone = game("alone")
        File(alone, "Graphics/Titles").mkdirs()
        File(alone, "Graphics/Titles/title.png").writeBytes(ByteArray(300))
        assertEquals(listOf("Graphics/Titles/title.png"), names(alone))
    }

    @Test
    fun onlyTheThreeGraphicsFoldersAndKnownFormatsAreCandidates() {
        val game = game()
        image(game, "Graphics/Battlers/title.png")
        image(game, "Graphics/Other/title.png")
        image(game, "Pictures/title.png")
        File(game, "Graphics/Titles/.png").apply { parentFile.mkdirs() }.writeBytes(big)
        File(game, "Graphics/Titles/no_extension").writeBytes(big)

        assertEquals(emptyList<String>(), names(game))
        assertNull(CoverFinder.best(game))
    }

    @Test
    fun aPackedGameHasNoCandidates() {
        val game = game()
        File(game, "Game.rgss3a").writeBytes(big)

        assertTrue(CoverFinder.candidates(game).isEmpty())
    }

    @Test
    fun sampleSizeKeepsTheDecodedImageAtLeastTheCoverSize() {
        assertEquals(1, CoverFinder.sampleSize(640, 480))
        assertEquals(2, CoverFinder.sampleSize(1024, 768))
        assertEquals(4, CoverFinder.sampleSize(4000, 3000))
        assertEquals(1, CoverFinder.sampleSize(0, 0))
        assertEquals(1, CoverFinder.sampleSize(-5, 7))
        for (edge in listOf(513, 1000, 2049, 6000, 16384)) {
            val sample = CoverFinder.sampleSize(edge, 1)
            assertTrue("sample $sample for $edge", edge / sample >= CoverFinder.MAX_EDGE)
            assertEquals(0, sample and (sample - 1))
        }
    }

    @Test
    fun scaledSizeKeepsTheAspectRatioAndNeverEnlarges() {
        assertEquals(512 to 384, CoverFinder.scaledSize(1024, 768))
        assertEquals(300 to 200, CoverFinder.scaledSize(300, 200))
        assertEquals(512 to 512, CoverFinder.scaledSize(512, 512))
        assertEquals(1 to 512, CoverFinder.scaledSize(1, 100_000))
    }

    @Test
    fun aCachedCoverIsReusedWhileItIsNotOlderThanItsSource() {
        val game = game()
        val covers = folder.newFolder("covers")
        val source = image(game, "Graphics/Titles/title.png")
        val cache = CoverFiles.fileFor(covers, "abc").apply { writeBytes(big) }

        cache.setLastModified(source.lastModified() + 1000)
        assertEquals(cache, CoverFiles.reusable(covers, "abc") { source })

        cache.setLastModified(source.lastModified() - 5000)
        assertNull(CoverFiles.reusable(covers, "abc") { source })
    }

    @Test
    fun noSourceOrNoCacheOrAnEmptyCacheMeansNoCover() {
        val game = game()
        val covers = folder.newFolder("covers")
        assertNull(CoverFiles.reusable(covers, "abc") { null })

        val source = image(game, "Graphics/Titles/title.png")
        assertNull(CoverFiles.reusable(covers, "abc") { source })

        CoverFiles.fileFor(covers, "abc").writeBytes(ByteArray(0))
        assertNull(CoverFiles.reusable(covers, "abc") { source })
    }

    private fun game(name: String = "game"): File = folder.newFolder(name)

    private fun image(game: File, relative: String): File {
        val file = File(game, relative)
        file.parentFile.mkdirs()
        file.writeBytes(big)
        return file
    }

    /** Candidates as paths relative to [game], best first. */
    private fun names(game: File): List<String> = CoverFinder.candidates(game).map { it.relativeTo(game).path }
}
