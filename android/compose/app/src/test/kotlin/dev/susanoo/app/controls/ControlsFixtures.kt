package dev.susanoo.app.controls

import java.io.File

/** The Rust-written controls fixtures in `tests/compat/android-controls`, found from the module folder upward. */
internal object ControlsFixtures {
    fun file(name: String): File {
        var current: File? = File("").absoluteFile
        while (current != null) {
            val candidate = File(current, "tests/compat/android-controls/$name")
            if (candidate.isFile) return candidate
            current = current.parentFile
        }
        error("fixture $name not found above ${File("").absolutePath}")
    }
}
