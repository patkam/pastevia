package com.pastevia.app

import android.content.ClipData
import android.content.ClipboardManager
import android.content.ContentResolver
import android.content.Context
import java.io.ByteArrayOutputStream
import java.io.InputStream

class ClipboardImage(private val context: Context) {
    private val manager = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager

    fun read(): Pair<String, ByteArray>? = from(manager.primaryClip, context.contentResolver)

    fun write(mime: String, bytes: ByteArray) {
        manager.setPrimaryClip(clip(context, mime, bytes))
    }

    companion object {
        const val LIMIT = 10 * 1024 * 1024 + 1
        private val TYPES = setOf("image/png", "image/jpeg")

        fun clip(context: Context, mime: String, bytes: ByteArray): ClipData =
            ClipData.newUri(context.contentResolver, "Pastevia", ImageProvider.hold(context, mime, bytes))

        fun from(clip: ClipData?, resolver: ContentResolver): Pair<String, ByteArray>? {
            clip ?: return null
            for (i in 0 until clip.itemCount) {
                val uri = clip.getItemAt(i).uri ?: continue
                if (uri.scheme != ContentResolver.SCHEME_CONTENT) continue
                val type = resolver.getType(uri) ?: continue
                if (type !in TYPES) continue
                val bytes = resolver.openInputStream(uri)?.use { limited(it) } ?: continue
                return type to bytes
            }
            return null
        }

        private fun limited(input: InputStream): ByteArray {
            val out = ByteArrayOutputStream()
            val buf = ByteArray(64 * 1024)
            while (out.size() < LIMIT) {
                val n = input.read(buf, 0, minOf(buf.size, LIMIT - out.size()))
                if (n < 0) break
                out.write(buf, 0, n)
            }
            return out.toByteArray()
        }
    }
}
