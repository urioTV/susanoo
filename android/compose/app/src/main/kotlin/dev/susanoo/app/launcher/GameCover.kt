package dev.susanoo.app.launcher

import android.graphics.Bitmap
import androidx.core.graphics.scale
import android.graphics.BitmapFactory
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import dev.susanoo.app.data.CoverFiles
import dev.susanoo.app.data.CoverFinder
import dev.susanoo.app.data.SusanooPaths
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.util.concurrent.Semaphore
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * The game's cover for its card, or `null` while it loads or when the game has
 * none (the card then shows its identity colour and initial).
 *
 * The picture comes off the main thread (`Dispatchers.IO`) and is kept only while
 * the card is shown: the cached PNG is the persistent copy.
 */
@Composable
fun rememberCoverImage(gameDir: String, id: String): ImageBitmap? {
    val context = LocalContext.current
    val coversDir = remember(context) { SusanooPaths(context.filesDir).coversDir }
    val picture by produceState<ImageBitmap?>(initialValue = null, gameDir, id, coversDir) {
        value = withContext(Dispatchers.IO) {
            CoverImages.load(File(gameDir), id, coversDir)?.asImageBitmap()
        }
    }
    return picture
}

/**
 * Cover loading for the cards (`cover::for_game`, on the device).
 *
 * 1. A cached cover (`covers/<id>.png`) that is not older than its source is
 *    decoded and used.
 * 2. Otherwise the game's images are tried best first (`CoverFinder`): the first
 *    one that decodes is scaled to the cover size, cached, and used.
 * 3. Otherwise there is no cover.
 *
 * Decoding is bounded: the source is read at a sample size that keeps the
 * picture at least as large as the cover, the file size is capped, and at most
 * [MAX_CONCURRENT] decodes run at once, so a long grid of games does not spike
 * memory. A failed cache write costs only the next start's decode.
 */
internal object CoverImages {
    private const val MAX_CONCURRENT = 2
    private val gate = Semaphore(MAX_CONCURRENT)

    /** The cover of the game at [gameDir], or `null`. Call off the main thread. */
    fun load(gameDir: File, id: String, coversDir: File): Bitmap? {
        gate.acquire()
        try {
            val cached = CoverFiles.reusable(coversDir, id) { CoverFinder.best(gameDir) }
            if (cached != null) {
                decode(cached)?.let { return it }
            }
            for (source in CoverFinder.candidates(gameDir)) {
                val picture = decode(source) ?: continue
                writeCache(CoverFiles.fileFor(coversDir, id), picture)
                return picture
            }
            return null
        } finally {
            gate.release()
        }
    }

    /** The image at [file], scaled to the cover size; `null` when it does not decode. */
    private fun decode(file: File): Bitmap? {
        if (!file.isFile || file.length() > CoverFinder.MAX_SOURCE_BYTES) return null
        return try {
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeFile(file.path, bounds)
            if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null
            val options = BitmapFactory.Options().apply {
                inSampleSize = CoverFinder.sampleSize(bounds.outWidth, bounds.outHeight)
                inPreferredConfig = Bitmap.Config.ARGB_8888
            }
            val decoded = BitmapFactory.decodeFile(file.path, options) ?: return null
            val (width, height) = CoverFinder.scaledSize(decoded.width, decoded.height)
            if (width == decoded.width && height == decoded.height) {
                decoded
            } else {
                decoded.scale(width, height, true).also { decoded.recycle() }
            }
        } catch (outOfMemory: OutOfMemoryError) {
            // A picture too big for this device is no cover; the card shows its identity.
            null
        }
    }

    /**
     * Writes [picture] as PNG to [target] through a temporary sibling and a rename,
     * so an interrupted write never leaves a half-written cover behind. Failures
     * are ignored: the picture is still shown.
     */
    private fun writeCache(target: File, picture: Bitmap) {
        val temporary = File(target.parentFile, "${target.name}.${System.nanoTime()}.tmp")
        try {
            target.parentFile?.mkdirs()
            FileOutputStream(temporary).use { out ->
                if (!picture.compress(Bitmap.CompressFormat.PNG, 100, out)) throw IOException("PNG encoding failed")
                out.fd.sync()
            }
            Files.move(temporary.toPath(), target.toPath(), StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING)
        } catch (failed: IOException) {
            // Nothing is cached; the next show decodes again.
        } catch (failed: SecurityException) {
            // The cache folder is not writable; the picture is still shown.
        } finally {
            temporary.delete()
        }
    }
}
