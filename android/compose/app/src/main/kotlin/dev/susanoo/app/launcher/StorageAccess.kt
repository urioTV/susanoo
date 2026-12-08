package dev.susanoo.app.launcher

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import androidx.annotation.RequiresApi
import androidx.core.net.toUri
import android.os.Build
import android.os.Environment
import android.provider.Settings
import androidx.core.content.ContextCompat

/**
 * Access to the shared storage that holds the games. Android 11 and later use
 * `MANAGE_EXTERNAL_STORAGE` (the "All files access" page); Android 9-10 use
 * `READ_EXTERNAL_STORAGE`. Nothing is requested at start-up: the launcher shows
 * the state and asks only when the player presses ALLOW ACCESS.
 */
object StorageAccess {
    /** Whether the shared storage can be listed by this app. */
    fun granted(context: Context): Boolean =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            Environment.isExternalStorageManager()
        } else {
            ContextCompat.checkSelfPermission(context, Manifest.permission.READ_EXTERNAL_STORAGE) ==
                PackageManager.PERMISSION_GRANTED
        }

    /** The runtime permission to ask for on Android 9-10; not used from 11 on. */
    val legacyPermission: String = Manifest.permission.READ_EXTERNAL_STORAGE

    /** Whether the request goes through the system "All files access" page (Android 11+). */
    val usesAllFilesPage: Boolean
        get() = Build.VERSION.SDK_INT >= Build.VERSION_CODES.R

    /**
     * The "All files access" page for this app (Android 11+). The caller falls
     * back to [appDetailsIntent] when the device has no such page.
     */
    @RequiresApi(Build.VERSION_CODES.R)
    fun allFilesIntent(context: Context): Intent =
        Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, "package:${context.packageName}".toUri())

    /** The app's details page: where the permission is switched on when no all-files page exists. */
    fun appDetailsIntent(context: Context): Intent =
        Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, "package:${context.packageName}".toUri())
}
