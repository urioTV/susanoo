package dev.susanoo.app.data

import java.io.File
import java.io.IOException
import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject

/** Non-negative integers, the range of the Rust `usize` and `u64` fields. */
internal val NON_NEGATIVE = 0L..Long.MAX_VALUE

/**
 * Strict, typed reads of one JSON object, mirroring serde's rules for the
 * Rust structs: a missing key or a `null` takes the default; a value of the
 * wrong JSON type is a schema error (the Rust reader refuses such a file too).
 */
internal class Fields(private val json: JSONObject) {
    private fun raw(key: String): Any? {
        if (!json.has(key)) return null
        val value = json.opt(key)
        return if (value == null || value == JSONObject.NULL) null else value
    }

    fun optString(key: String): String? = when (val value = raw(key)) {
        null -> null
        is String -> value
        else -> throw SchemaException("$key: expected a string")
    }

    fun string(key: String, default: String): String = optString(key) ?: default

    fun boolean(key: String, default: Boolean): Boolean = when (val value = raw(key)) {
        null -> default
        is Boolean -> value
        else -> throw SchemaException("$key: expected a boolean")
    }

    fun optLong(key: String, range: LongRange = Long.MIN_VALUE..Long.MAX_VALUE): Long? {
        val number = when (val value = raw(key) ?: return null) {
            is Int -> value.toLong()
            is Long -> value
            else -> throw SchemaException("$key: expected an integer")
        }
        if (number !in range) throw SchemaException("$key: $number is out of range")
        return number
    }

    fun int(key: String, default: Int, min: Int = Int.MIN_VALUE, max: Int = Int.MAX_VALUE): Int =
        optLong(key, min.toLong()..max.toLong())?.toInt() ?: default

    fun optFloat(key: String): Float? = when (val value = raw(key)) {
        null -> null
        is Number -> value.toFloat()
        else -> throw SchemaException("$key: expected a number")
    }

    fun optObject(key: String): JSONObject? = when (val value = raw(key)) {
        null -> null
        is JSONObject -> value
        else -> throw SchemaException("$key: expected an object")
    }

    fun optArray(key: String): JSONArray? = when (val value = raw(key)) {
        null -> null
        is JSONArray -> value
        else -> throw SchemaException("$key: expected an array")
    }

    fun strings(key: String): List<String> {
        val array = optArray(key) ?: return emptyList()
        return (0 until array.length()).map { index ->
            array.opt(index) as? String ?: throw SchemaException("$key[$index]: expected a string")
        }
    }
}

/**
 * The fields of [json] that this version does not know, each kept as its JSON
 * text. Writing them back is how an older Susanoo keeps what a newer one
 * stored in the same object.
 */
internal fun unknownFields(json: JSONObject, known: Set<String>): Map<String, String> {
    val result = LinkedHashMap<String, String>()
    val keys = json.keys()
    while (keys.hasNext()) {
        val key = keys.next()
        if (key !in known) result[key] = encodeJsonValue(json.get(key))
    }
    return result
}

/** Puts the preserved unknown fields into [json]; known fields are put after. */
internal fun JSONObject.putUnknown(unknown: Map<String, String>): JSONObject {
    for ((key, text) in unknown) put(key, decodeJsonValue(text))
    return this
}

/** The JSON text of one value, through a one-element array (the only public way to get it). */
internal fun encodeJsonValue(value: Any?): String {
    val text = JSONArray().put(value ?: JSONObject.NULL).toString()
    return text.substring(1, text.length - 1)
}

internal fun decodeJsonValue(text: String): Any = JSONArray("[$text]").get(0)

/**
 * Whole-file operations shared by every store: read with the version check,
 * decode with the corrupt-file check, write atomically.
 */
internal object JsonFile {
    /**
     * The parsed object of [file], or `null` when there is no file.
     *
     * Throws [UnsupportedVersionException] for a newer format and
     * [CorruptStoreException] for a file that is not a JSON object. A file
     * without a `version` key is read as [supported].
     */
    fun read(file: File, supported: Int): JSONObject? {
        if (!file.isFile) return null
        val text = try {
            AtomicFiles.readUtf8(file)
        } catch (error: java.nio.charset.CharacterCodingException) {
            throw CorruptStoreException(file, "not UTF-8", error)
        }
        val json = try {
            JSONObject(text)
        } catch (error: JSONException) {
            throw CorruptStoreException(file, "not a JSON object: ${error.message}", error)
        }
        val version = decode(file) { Fields(json).int("version", supported, 0, Int.MAX_VALUE) }
        if (version > supported) throw UnsupportedVersionException(file, version, supported)
        return json
    }

    /** Runs [block]; a schema or JSON error becomes [CorruptStoreException] for [file]. */
    fun <T> decode(file: File, block: () -> T): T = try {
        block()
    } catch (error: SchemaException) {
        throw CorruptStoreException(file, error.message ?: "does not match the schema", error)
    } catch (error: JSONException) {
        throw CorruptStoreException(file, error.message ?: "malformed JSON", error)
    }

    /** Writes [json] pretty-printed with two spaces, as `serde_json::to_string_pretty` does. */
    @Throws(IOException::class)
    fun write(file: File, json: JSONObject) {
        AtomicFiles.write(file, json.toString(2))
    }
}
