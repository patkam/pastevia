package com.pastevia.app

import android.content.ClipData
import android.content.ContentProvider
import android.content.ContentResolver
import android.content.ContentValues
import android.content.ContextWrapper
import android.content.pm.ProviderInfo
import android.content.res.AssetFileDescriptor
import android.database.Cursor
import android.net.Uri
import android.os.Bundle
import android.os.PersistableBundle
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import java.io.FileNotFoundException

private class CountingProvider : ContentProvider() {
    var opened = 0

    override fun openTypedAssetFile(uri: Uri, mimeTypeFilter: String, opts: Bundle?): AssetFileDescriptor? {
        opened++
        throw FileNotFoundException()
    }

    override fun onCreate() = true
    override fun getType(uri: Uri) = "text/plain"
    override fun query(u: Uri, p: Array<String>?, s: String?, a: Array<String>?, o: String?): Cursor? = null
    override fun insert(uri: Uri, values: ContentValues?): Uri? = null
    override fun delete(uri: Uri, s: String?, a: Array<String>?) = 0
    override fun update(uri: Uri, values: ContentValues?, s: String?, a: Array<String>?) = 0
}

@RunWith(AndroidJUnit4::class)
class ClipboardTextTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    @Test
    fun read_without_focus_is_refused_as_empty() {
        val clip = ClipboardText(context)
        clip.write("pv19-background")
        assertNull(clip.read())
    }

    @Test
    fun sync_reads_plain_text() {
        val clip = ClipData.newPlainText("x", "hello")
        assertEquals("hello", ClipboardText(context).forSync(clip))
    }

    @Test
    fun sync_skips_text_marked_sensitive() {
        val clip = ClipData.newPlainText("x", "secret")
        clip.description.extras = PersistableBundle().apply {
            putBoolean("android.content.extra.IS_SENSITIVE", true)
        }
        assertNull(ClipboardText(context).forSync(clip))
    }

    @Test
    fun sync_never_opens_a_copied_uri() {
        val provider = CountingProvider().apply { attachInfo(context, ProviderInfo()) }
        val wrapped = object : ContextWrapper(context) {
            override fun getContentResolver() = ContentResolver.wrap(provider)
        }
        val clip = ClipData.newRawUri("x", Uri.parse("content://com.example.notes/1"))
        assertNull(ClipboardText(wrapped).forSync(clip))
        assertEquals(0, provider.opened)
    }

    @Test
    fun sync_ignores_missing_and_empty_clips() {
        assertNull(ClipboardText(context).forSync(null))
        assertNull(ClipboardText(context).forSync(ClipData.newPlainText("x", "")))
    }
}
