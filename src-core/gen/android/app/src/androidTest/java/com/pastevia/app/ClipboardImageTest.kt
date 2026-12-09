package com.pastevia.app

import android.content.ClipData
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class ClipboardImageTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext
    private val resolver = context.contentResolver
    private val png = byteArrayOf(-119, 80, 78, 71, 13, 10, 26, 10, 1, 2, 3)

    @Test
    fun write_then_read_round_trips_through_the_provider() {
        val clip = ClipboardImage.clip(context, "image/png", png)
        val got = ClipboardImage.from(clip, resolver)!!
        assertEquals("image/png", got.first)
        assertArrayEquals(png, got.second)
    }

    @Test
    fun text_and_missing_clips_have_no_image() {
        assertNull(ClipboardImage.from(ClipData.newPlainText("x", "y"), resolver))
        assertNull(ClipboardImage.from(null, resolver))
    }

    @Test
    fun unsupported_type_is_skipped() {
        val clip = ClipboardImage.clip(context, "image/webp", png)
        assertNull(ClipboardImage.from(clip, resolver))
    }

    @Test
    fun oversized_read_is_cut_one_byte_past_the_limit() {
        val big = ByteArray(ClipboardImage.LIMIT + 1)
        val clip = ClipboardImage.clip(context, "image/jpeg", big)
        val got = ClipboardImage.from(clip, resolver)!!
        assertEquals(ClipboardImage.LIMIT, got.second.size)
    }

    @Test
    fun provider_is_not_exported_and_holds_one_image() {
        val info = context.packageManager.resolveContentProvider("${context.packageName}.image", 0)!!
        assertEquals(false, info.exported)
        ClipboardImage.clip(context, "image/png", png)
        val second = byteArrayOf(-1, -40, -1, 9)
        val clip = ClipboardImage.clip(context, "image/jpeg", second)
        assertArrayEquals(second, ClipboardImage.from(clip, resolver)!!.second)
    }
}
