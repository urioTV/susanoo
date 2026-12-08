package dev.susanoo.app.data

import java.io.File
import java.io.IOException

/** A store file could not be read or written as this format. */
open class StoreException(message: String, cause: Throwable? = null) : IOException(message, cause)

/**
 * The file exists but does not match the format: invalid UTF-8, invalid JSON
 * or a value of the wrong type. The file is left as it is; stores never write
 * over it, so the player's data is still there for a repair or a report.
 */
class CorruptStoreException(val file: File, reason: String, cause: Throwable? = null) :
    StoreException("${file.path}: $reason", cause)

/**
 * The file was written by a newer Susanoo. It is neither read nor overwritten:
 * downgrading must not destroy what a newer version stored.
 */
class UnsupportedVersionException(val file: File, val version: Int, val supported: Int) :
    StoreException("${file.path}: format version $version is newer than $supported")

/** A JSON value does not match the schema. Stores turn it into [CorruptStoreException]. */
internal class SchemaException(message: String) : Exception(message)
