package dev.susanoo.app.data

import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.nio.ByteBuffer
import java.nio.charset.CodingErrorAction
import java.nio.file.AtomicMoveNotSupportedException
import java.nio.file.Files
import java.nio.file.StandardCopyOption

/** Reads and writes store files: UTF-8 text, written atomically. */
internal object AtomicFiles {
    /**
     * Reads the whole file as strict UTF-8. A malformed byte throws
     * `CharacterCodingException`, as the Rust reader's `read_to_string` does.
     */
    fun readUtf8(file: File): String {
        val bytes = Files.readAllBytes(file.toPath())
        return Charsets.UTF_8.newDecoder()
            .onMalformedInput(CodingErrorAction.REPORT)
            .onUnmappableCharacter(CodingErrorAction.REPORT)
            .decode(ByteBuffer.wrap(bytes))
            .toString()
    }

    /**
     * Writes [text] to a temporary file beside [target], flushes it to the
     * disk and renames it over [target]. A reader sees the old file or the new
     * one, never half of a write. The temporary file is removed on failure.
     *
     * The temporary name (`<name>.tmp`) is the one `susanoo-core` uses too.
     */
    fun write(target: File, text: String) {
        val absolute = target.absoluteFile
        absolute.parentFile?.let { Files.createDirectories(it.toPath()) }
        val temporary = File(absolute.parentFile, absolute.name + ".tmp")
        try {
            FileOutputStream(temporary).use { stream ->
                stream.write(text.toByteArray(Charsets.UTF_8))
                stream.flush()
                stream.fd.sync()
            }
            try {
                Files.move(
                    temporary.toPath(),
                    absolute.toPath(),
                    StandardCopyOption.ATOMIC_MOVE,
                    StandardCopyOption.REPLACE_EXISTING,
                )
            } catch (unsupported: AtomicMoveNotSupportedException) {
                Files.move(temporary.toPath(), absolute.toPath(), StandardCopyOption.REPLACE_EXISTING)
            }
        } catch (error: IOException) {
            Files.deleteIfExists(temporary.toPath())
            throw error
        }
    }
}
