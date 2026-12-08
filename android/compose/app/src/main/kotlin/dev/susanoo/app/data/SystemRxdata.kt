package dev.susanoo.app.data

import java.io.File
import java.io.IOException
import java.nio.file.Files

/** What a game's `Data/System.rxdata` tells the launcher: the title and the version id. */
data class SystemData(
    /** `@game_title`, trimmed; `null` when absent or blank. */
    val gameTitle: String?,
    /** `@version_id`, when it is an integer. */
    val versionId: Long?,
)

/**
 * Reads the two fields the launcher shows from a game's System data
 * (`metadata::read`, the `System.rxdata` part).
 *
 * This is not a Marshal loader. It walks the Ruby Marshal 4.8 stream of the
 * file (the format of `crates/rmarshal`) without building objects, keeps only
 * the top-level object's `game_title` and `version_id` instance variables, and
 * refuses anything it does not know. Nothing in the file is executed.
 *
 * Limits, all checked before any allocation: the file is at most
 * [MAX_FILE_BYTES], nesting at most [MAX_DEPTH], at most [MAX_NODES] values, and
 * every length or count must fit in the bytes that remain. A file that breaks
 * any of them gives `null`, the same as a file that is missing: the scan goes on
 * and the game shows the title from `Game.ini`, or its folder name.
 */
object SystemRxdata {
    /**
     * The largest System file read. Real ones are a few kilobytes; `rmarshal`
     * allows 64 MiB. A larger file counts as unreadable.
     */
    const val MAX_FILE_BYTES: Long = 8L * 1024 * 1024

    /** Nesting depth of values (`rmarshal::MAX_DEPTH`). */
    const val MAX_DEPTH = 128

    /** Values in one stream (`rmarshal::MAX_NODES`). */
    const val MAX_NODES = 1 shl 20

    /** The file names, in the order `metadata.rs` tries them. */
    private val NAMES = listOf("System.rxdata", "System.rvdata", "System.rvdata2")

    /**
     * The System data of the game at [gameDir], or `null` when there is none, it
     * cannot be read, or it does not parse. Like `metadata.rs`, the first of the
     * three names that is readable is the one used; a file that does not parse
     * is not replaced by the next name.
     */
    fun read(gameDir: File): SystemData? {
        val data = dataDirectory(gameDir) ?: return null
        for (name in NAMES) {
            val file = data.listFiles()
                ?.sortedBy { it.name }
                ?.firstOrNull { it.name.equals(name, ignoreCase = true) && it.isFile }
                ?: continue
            val bytes = readBounded(file) ?: continue
            return parse(bytes)
        }
        return null
    }

    /** The `Data` folder of [gameDir] (any case), or `null`. */
    private fun dataDirectory(gameDir: File): File? =
        gameDir.listFiles()
            ?.sortedBy { it.name }
            ?.firstOrNull { it.name.equals("Data", ignoreCase = true) && it.isDirectory }

    /** The bytes of [file] when it is a regular file no larger than [MAX_FILE_BYTES]; `null` otherwise. */
    private fun readBounded(file: File): ByteArray? {
        return try {
            val path = file.toPath()
            // Links are followed, as `fs::read` does in metadata.rs.
            if (!Files.isRegularFile(path) || Files.size(path) > MAX_FILE_BYTES) return null
            Files.readAllBytes(path)
        } catch (unreadable: IOException) {
            null
        }
    }

    /**
     * Parses the bytes of a System file. `null` for anything that is not a
     * Marshal 4.8 stream holding an object with these fields. Never throws.
     */
    internal fun parse(bytes: ByteArray): SystemData? {
        if (bytes.size > MAX_FILE_BYTES) return null
        if (bytes.size < 2 || bytes[0] != MAJOR || bytes[1] != MINOR) return null
        val top = try {
            MarshalWalker(bytes).value(0)
        } catch (malformed: RuntimeException) {
            // MalformedMarshal for every rule the walker checks. Any other
            // runtime exception is a bug in the walker, and it must not stop a
            // scan either.
            return null
        }
        if (top !is MarshalObject) return null
        return SystemData(
            gameTitle = ivar(top, "game_title")?.let(::textOf)?.trim()?.takeIf { it.isNotEmpty() },
            versionId = ivar(top, "version_id") as? Long,
        )
    }

    /** The first instance variable called [name] (the `@` is optional), as `rmarshal::Value::ivar` finds it. */
    private fun ivar(objectValue: MarshalObject, name: String): Any? =
        objectValue.ivars.firstOrNull { (key, _) -> key.removePrefix("@") == name }?.second

    /** Text of a string or a symbol, as `rmarshal::Value::as_str`. */
    private fun textOf(value: Any): String? = when (value) {
        is String -> value
        is MarshalSymbol -> value.name
        else -> null
    }

    private const val MAJOR: Byte = 4
    private const val MINOR: Byte = 8
}

/** A Marshal user object: its class and its instance variables, in order. */
internal class MarshalObject(val className: String, val ivars: List<Pair<String, Any?>>)

/** A Marshal symbol (its name, without the colon). */
internal class MarshalSymbol(val name: String)

/** A value the walker has to step over but does not need. */
private object Skipped

/** The stream is not valid for this reader; it is never shown to the player. */
internal class MalformedMarshal(message: String) : RuntimeException(message)

/**
 * A walker over a Marshal 4.8 stream that returns only what the launcher uses:
 * strings (`'"'`, text as UTF-8 with replacement characters, as `rmarshal` maps
 * them), integers (`'i'`, and a `'l'` that fits in a `Long`), symbols, and the
 * instance variables of plain objects. Everything else is read to keep the
 * position right and returned as [Skipped].
 *
 * Symbol links (`';'`) are resolved through the symbol table. Object links
 * (`'@'`) only need their index read. The object table is not kept, because
 * nothing here looks an object up again.
 */
private class MarshalWalker(private val bytes: ByteArray) {
    private var position = 2
    private var nodes = 0
    private val symbols = ArrayList<String>()

    /** Reads one value at [depth]. */
    fun value(depth: Int): Any? {
        if (depth > SystemRxdata.MAX_DEPTH) throw MalformedMarshal("nesting too deep")
        if (++nodes > SystemRxdata.MAX_NODES) throw MalformedMarshal("too many values")
        return when (val type = next().toInt().toChar()) {
            '0' -> null
            'T' -> true
            'F' -> false
            'i' -> long()
            'l' -> bignum()
            'f' -> {
                skipBytes()
                Skipped
            }
            '"' -> String(bytes(), Charsets.UTF_8)
            ':' -> MarshalSymbol(symbolBody())
            ';' -> symbolLink()
            '@' -> {
                long()
                Skipped
            }
            '[' -> {
                repeat(count()) { value(depth + 1) }
                Skipped
            }
            '{' -> {
                repeat(count()) {
                    value(depth + 1)
                    value(depth + 1)
                }
                Skipped
            }
            '}' -> {
                repeat(count()) {
                    value(depth + 1)
                    value(depth + 1)
                }
                value(depth + 1)
                Skipped
            }
            'o' -> {
                val className = symbol(depth + 1)
                MarshalObject(className, pairs(count(), depth))
            }
            'S' -> {
                symbol(depth + 1)
                repeat(count()) {
                    symbol(depth + 1)
                    value(depth + 1)
                }
                Skipped
            }
            'I' -> {
                val inner = value(depth + 1)
                val extra = pairs(count(), depth)
                if (inner is MarshalObject) MarshalObject(inner.className, inner.ivars + extra) else inner
            }
            'e', 'C' -> {
                symbol(depth + 1)
                value(depth + 1)
            }
            'U' -> {
                symbol(depth + 1)
                value(depth + 1)
                Skipped
            }
            'u' -> {
                symbol(depth + 1)
                skipBytes()
                Skipped
            }
            '/' -> {
                skipBytes()
                next()
                Skipped
            }
            'c', 'm', 'M' -> {
                skipBytes()
                Skipped
            }
            else -> throw MalformedMarshal("unsupported type '$type'")
        }
    }

    /** `count` pairs of a symbol key and a value. */
    private fun pairs(count: Int, depth: Int): List<Pair<String, Any?>> {
        val result = ArrayList<Pair<String, Any?>>(minOf(count, 64))
        repeat(count) {
            val key = symbol(depth + 1)
            result += key to value(depth + 1)
        }
        return result
    }

    /** A symbol in a key or class position: a definition, a link, or an `I`-wrapped definition. */
    private fun symbol(depth: Int): String = when (val type = next().toInt().toChar()) {
        ':' -> symbolBody()
        ';' -> symbolLink().name
        'I' -> {
            if (depth > SystemRxdata.MAX_DEPTH) throw MalformedMarshal("nesting too deep")
            if (next().toInt().toChar() != ':') throw MalformedMarshal("symbol expected")
            val name = symbolBody()
            pairs(count(), depth)
            name
        }
        else -> throw MalformedMarshal("symbol expected, got '$type'")
    }

    private fun symbolBody(): String {
        val name = String(bytes(), Charsets.UTF_8)
        symbols += name
        return name
    }

    private fun symbolLink(): MarshalSymbol {
        val index = long()
        if (index < 0 || index >= symbols.size) throw MalformedMarshal("unknown symbol link $index")
        return MarshalSymbol(symbols[index.toInt()])
    }

    /** `'l'`: sign, then the number of 16-bit words, then the words. Only values that fit a `Long`. */
    private fun bignum(): Long {
        val sign = next().toInt().toChar()
        val words = count()
        val size = words * 2
        if (size > 8 || position + size > bytes.size) throw MalformedMarshal("bignum does not fit")
        var magnitude = 0L
        for (index in 0 until size) {
            magnitude = magnitude or ((bytes[position + index].toLong() and 0xff) shl (8 * index))
        }
        position += size
        return when (sign) {
            '+' -> if (magnitude < 0) throw MalformedMarshal("bignum does not fit") else magnitude
            '-' -> if (magnitude < 0) throw MalformedMarshal("bignum does not fit") else -magnitude
            else -> throw MalformedMarshal("bad bignum sign")
        }
    }

    /** A length or a count: a non-negative `r_long` no larger than the bytes left. */
    private fun count(): Int {
        val value = long()
        if (value < 0 || value > remaining()) throw MalformedMarshal("count out of range: $value")
        return value.toInt()
    }

    /** A length-prefixed byte string. */
    private fun bytes(): ByteArray {
        val length = count()
        val result = bytes.copyOfRange(position, position + length)
        position += length
        return result
    }

    private fun skipBytes() {
        val length = count()
        position += length
    }

    /** Marshal's `r_long`: a one-byte form for small values, else 1–4 little-endian bytes. */
    private fun long(): Long {
        val code = next().toInt()
        if (code == 0) return 0
        if (code > 0) {
            if (code > 4) return (code - 5).toLong()
            var result = 0L
            for (index in 0 until code) {
                result = result or ((next().toLong() and 0xff) shl (8 * index))
            }
            return result
        }
        if (code < -4) return (code + 5).toLong()
        val length = -code
        var result = -1L
        for (index in 0 until length) {
            result = result and (0xffL shl (8 * index)).inv()
            result = result or ((next().toLong() and 0xff) shl (8 * index))
        }
        return result
    }

    private fun next(): Byte {
        if (position >= bytes.size) throw MalformedMarshal("unexpected end of data")
        return bytes[position++]
    }

    private fun remaining(): Long = (bytes.size - position).toLong()
}
