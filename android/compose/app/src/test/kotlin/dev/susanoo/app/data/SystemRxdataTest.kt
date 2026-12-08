package dev.susanoo.app.data

import java.io.File
import java.util.Random
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/** The System.rxdata reader: fixtures from Ruby, hostile input, and the file rules. */
class SystemRxdataTest {
    @get:Rule
    val folder = TemporaryFolder()

    @Test
    fun aRuby31FileGivesTitleAndVersion() {
        val data = SystemRxdata.parse(fixture("system-rxdata-ruby31.rxdata"))

        assertEquals(SystemData(gameTitle = "From System", versionId = 42), data)
    }

    @Test
    fun aRuby34FileWithAFullSystemShapeGivesTitleAndVersion() {
        // Shared strings, symbol links, arrays, hashes, floats, a Struct, nested
        // objects and a bignum version id: everything the walker steps over.
        val data = SystemRxdata.parse(fixture("system-rxdata-ruby34.rxdata"))

        assertEquals(SystemData(gameTitle = "Gra ünïcode テスト", versionId = 1L shl 40), data)
    }

    @Test
    fun aMinimalFileWithoutEncodingFlagIsRead() {
        assertEquals(SystemData("Plain", 42), SystemRxdata.parse(fixture("system-rxdata-minimal.rxdata")))
    }

    @Test
    fun everyTruncatedPrefixIsRejectedNotThrownOn() {
        // The top object is complete only at its last byte, so every shorter
        // prefix is malformed and must give null, never an exception.
        val full = fixture("system-rxdata-ruby34.rxdata")
        for (length in 0 until full.size) {
            assertNull("prefix of $length bytes", SystemRxdata.parse(full.copyOf(length)))
        }
    }

    @Test
    fun randomDamageNeverThrows() {
        // Deterministic: each byte of the file is replaced in turn by a few
        // pseudo-random values. Whatever comes out, the reader must return.
        val random = Random(20260601L)
        for (sample in listOf("system-rxdata-ruby31.rxdata", "system-rxdata-ruby34.rxdata")) {
            val original = fixture(sample)
            for (index in original.indices) {
                repeat(8) {
                    val damaged = original.copyOf()
                    damaged[index] = random.nextInt(256).toByte()
                    SystemRxdata.parse(damaged)
                }
            }
        }
    }

    @Test
    fun notMarshalGivesNull() {
        assertNull(SystemRxdata.parse(ByteArray(0)))
        assertNull(SystemRxdata.parse(bytes("04")))
        assertNull(SystemRxdata.parse(bytes("0305 6f")))   // wrong version
        assertNull(SystemRxdata.parse("GIF89a".toByteArray()))
    }

    @Test
    fun aTopValueThatIsNotAnObjectGivesNull() {
        assertNull(SystemRxdata.parse(bytes("0408 69 06")))     // Integer 1
        assertNull(SystemRxdata.parse(bytes("0408 5b 00")))     // empty Array
    }

    @Test
    fun anObjectWithoutTheFieldsGivesNoTitleAndNoVersion() {
        // o:\x06S (no ivars)
        assertEquals(SystemData(null, null), SystemRxdata.parse(bytes("0408 6f 3a 06 53 00")))
    }

    @Test
    fun aBlankTitleIsNoTitle() {
        // @game_title = "   " (no encoding flag)
        val blank = "0408 6f 3a 06 53 06 3a 10 40 67 61 6d 65 5f 74 69 74 6c 65 22 08 20 20 20"
        assertEquals(SystemData(null, null), SystemRxdata.parse(bytes(blank)))
    }

    @Test
    fun aVersionThatIsNotAnIntegerIsIgnored() {
        // @version_id = "7"
        val text = "0408 6f 3a 06 53 06 3a 10 40 76 65 72 73 69 6f 6e 5f 69 64 22 06 37"
        assertEquals(SystemData(null, null), SystemRxdata.parse(bytes(text)))
    }

    @Test
    fun aBignumWiderThanALongMakesTheFileInvalid() {
        // @version_id = 2**64 as a Bignum: sign +, 5 sixteen-bit words (10 bytes).
        val wide = "0408 6f 3a 06 53 06 3a 10 40 76 65 72 73 69 6f 6e 5f 69 64 " +
            "6c 2b 0a 00 00 00 00 00 00 00 00 01 00"
        assertNull(SystemRxdata.parse(bytes(wide)))
    }

    @Test
    fun aNegativeNumberIsReadFromTheStream() {
        // @version_id = -1: Marshal writes -1 as the byte 0xfa.
        val negative = "0408 6f 3a 06 53 06 3a 10 40 76 65 72 73 69 6f 6e 5f 69 64 69 fa"
        assertEquals(-1L, SystemRxdata.parse(bytes(negative))?.versionId)
    }

    @Test
    fun anUnknownSymbolLinkIsMalformed() {
        // The ivar name is a link to symbol 1, but only symbol 0 ("S") is defined.
        assertNull(SystemRxdata.parse(bytes("0408 6f 3a 06 53 06 3b 06 30")))
    }

    @Test
    fun anUnsupportedTypeIsMalformed() {
        // 'd' (T_DATA) is not read: its layout depends on the class.
        val data = "0408 6f 3a 06 53 06 3a 10 40 67 61 6d 65 5f 74 69 74 6c 65 64 00"
        assertNull(SystemRxdata.parse(bytes(data)))
    }

    @Test
    fun aCountLargerThanTheBytesLeftIsMalformed() {
        // An Array claiming 2**30 elements in a 10-byte stream: no allocation, no read.
        val huge = "0408 5b 04 00 00 00 40"
        assertNull(SystemRxdata.parse(bytes(huge)))
    }

    @Test
    fun deepNestingIsRefusedNotStackOverflowed() {
        // An object whose second ivar nests 300 one-element arrays: past MAX_DEPTH.
        assertNull(SystemRxdata.parse(bytes(objectWithNestedArrays(300))))
    }

    @Test
    fun aNestedFileWithinTheDepthLimitIsStillRead() {
        // The same shape at depth 20 is within the limit: the title is read.
        assertEquals(SystemData("Okay", null), SystemRxdata.parse(bytes(objectWithNestedArrays(20))))
    }

    @Test
    fun aFileRoundTripsAsTheParserSeesIt() {
        val file = folder.newFile("System.rxdata")
        file.writeBytes(fixture("system-rxdata-minimal.rxdata"))

        assertEquals(SystemData("Plain", 42), SystemRxdata.parse(file.readBytes()))
    }

    @Test
    fun readFindsTheDataFolderAndTheFileInAnyCase() {
        val game = folder.newFolder("Game")
        val data = File(game, "data").apply { mkdirs() }
        File(data, "system.RXDATA").writeBytes(fixture("system-rxdata-ruby31.rxdata"))

        assertEquals(SystemData("From System", 42), SystemRxdata.read(game))
    }

    @Test
    fun rvdataIsUsedWhenThereIsNoRxdata() {
        val game = folder.newFolder("Game")
        val data = File(game, "Data").apply { mkdirs() }
        File(data, "System.rvdata").writeBytes(fixture("system-rxdata-minimal.rxdata"))

        assertEquals(SystemData("Plain", 42), SystemRxdata.read(game))
    }

    @Test
    fun aDamagedFileIsNotReplacedByTheNextName() {
        // metadata.rs reads the first readable name and parses only that one.
        val game = folder.newFolder("Game")
        val data = File(game, "Data").apply { mkdirs() }
        File(data, "System.rxdata").writeText("not marshal")
        File(data, "System.rvdata").writeBytes(fixture("system-rxdata-minimal.rxdata"))

        assertNull(SystemRxdata.read(game))
    }

    @Test
    fun aFileOverTheLimitIsNotRead() {
        val game = folder.newFolder("Game")
        val data = File(game, "Data").apply { mkdirs() }
        File(data, "System.rxdata").outputStream().use { out ->
            fixture("system-rxdata-minimal.rxdata").let { out.write(it) }
            val zeros = ByteArray(64 * 1024)
            var written = 0L
            while (written <= SystemRxdata.MAX_FILE_BYTES) {
                out.write(zeros)
                written += zeros.size
            }
        }

        assertNull(SystemRxdata.read(game))
    }

    @Test
    fun aGameWithoutDataGivesNull() {
        assertNull(SystemRxdata.read(folder.newFolder("Empty")))
    }

    /**
     * An RPG::System-like object: @game_title = "Okay", then `nested` holding
     * [depth] one-element arrays around nil.
     */
    private fun objectWithNestedArrays(depth: Int): String =
        "0408 6f 3a 06 53 07 " +
            "3a 10 40 67 61 6d 65 5f 74 69 74 6c 65 22 09 4f 6b 61 79 " +
            "3a 0b 6e 65 73 74 65 64 " +
            "5b 06 ".repeat(depth) + "30"

    private fun fixture(name: String): ByteArray = Fixtures.file(name).readBytes()

    /** Hex with optional spaces, as written in the tests. */
    private fun bytes(hex: String): ByteArray {
        val clean = hex.filter { !it.isWhitespace() }
        return ByteArray(clean.length / 2) { clean.substring(it * 2, it * 2 + 2).toInt(16).toByte() }
    }
}
