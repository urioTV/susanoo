package dev.susanoo.app.data

import java.io.File
import org.json.JSONArray
import org.json.JSONObject

/**
 * The Rust-written fixtures in `tests/compat/android-data`, found by walking up
 * from the working directory (Gradle runs unit tests in the module folder).
 */
internal object Fixtures {
    val directory: File by lazy { locate() }

    fun file(name: String): File = File(directory, name)

    fun text(name: String): String = file(name).readText(Charsets.UTF_8)

    fun json(name: String): JSONObject = JSONObject(text(name))

    /** A copy of a fixture inside [folder], so a test can change it freely. */
    fun copyTo(name: String, folder: File): File {
        folder.mkdirs()
        return file(name).copyTo(File(folder, name), overwrite = true)
    }

    private fun locate(): File {
        var current: File? = File("").absoluteFile
        while (current != null) {
            val candidate = File(current, "tests/compat/android-data")
            if (candidate.isDirectory) return candidate
            current = current.parentFile
        }
        throw IllegalStateException("tests/compat/android-data not found above ${File("").absolutePath}")
    }
}

/**
 * Structural JSON equality. Numbers compare as numbers (`120` equals `120.0`),
 * and key order is ignored, because `org.json` does not keep it.
 */
internal fun sameJson(expected: Any?, actual: Any?): Boolean = when {
    expected == null || expected == JSONObject.NULL -> actual == null || actual == JSONObject.NULL
    expected is JSONObject -> actual is JSONObject &&
        expected.length() == actual.length() &&
        expected.keys().asSequence().all { key -> actual.has(key) && sameJson(expected.get(key), actual.get(key)) }
    expected is JSONArray -> actual is JSONArray &&
        expected.length() == actual.length() &&
        (0 until expected.length()).all { sameJson(expected.get(it), actual.get(it)) }
    expected is Number -> actual is Number && expected.toDouble() == actual.toDouble()
    else -> expected == actual
}

/** Every file under [root] with its bytes, for "this was not touched" checks. */
internal fun snapshot(root: File): Map<String, String> = root.walkTopDown()
    .filter { it.isFile }
    .associate { it.relativeTo(root).path to it.readText(Charsets.UTF_8) }
