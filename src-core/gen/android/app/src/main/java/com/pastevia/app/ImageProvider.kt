package com.pastevia.app

import android.content.ContentProvider
import android.content.ContentValues
import android.content.Context
import android.database.Cursor
import android.net.Uri
import android.os.ParcelFileDescriptor
import java.io.FileNotFoundException
import java.io.IOException

class ImageProvider : ContentProvider() {
    companion object {
        @Volatile
        private var held: Pair<String, ByteArray>? = null

        fun hold(context: Context, mime: String, bytes: ByteArray): Uri {
            held = mime to bytes
            return Uri.parse("content://${context.packageName}.image/clip")
        }
    }

    override fun onCreate() = true

    override fun getType(uri: Uri): String? = held?.first

    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
        if (mode != "r") throw SecurityException("read only")
        val bytes = held?.second ?: throw FileNotFoundException()
        val (read, write) = ParcelFileDescriptor.createPipe()
        Thread {
            try {
                ParcelFileDescriptor.AutoCloseOutputStream(write).use { it.write(bytes) }
            } catch (e: IOException) {
            }
        }.start()
        return read
    }

    override fun query(uri: Uri, projection: Array<String>?, selection: String?, args: Array<String>?, order: String?): Cursor? = null

    override fun insert(uri: Uri, values: ContentValues?): Uri? = null

    override fun update(uri: Uri, values: ContentValues?, selection: String?, args: Array<String>?) = 0

    override fun delete(uri: Uri, selection: String?, args: Array<String>?) = 0
}
