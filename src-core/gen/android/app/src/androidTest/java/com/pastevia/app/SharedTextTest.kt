package com.pastevia.app

import android.content.Intent
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class SharedTextTest {
    private fun share(type: String, text: String?, action: String = Intent.ACTION_SEND) =
        Intent(action).setType(type).apply { if (text != null) putExtra(Intent.EXTRA_TEXT, text) }

    @Test
    fun plain_text_share_is_read() {
        assertEquals("https://example.com/ทดสอบ", SharedText.from(share("text/plain", "https://example.com/ทดสอบ")))
    }

    @Test
    fun blank_text_is_ignored() {
        assertNull(SharedText.from(share("text/plain", "  \n")))
    }

    @Test
    fun missing_text_is_ignored() {
        assertNull(SharedText.from(share("text/plain", null)))
    }

    @Test
    fun non_text_type_is_ignored() {
        assertNull(SharedText.from(share("image/png", "x")))
    }

    @Test
    fun other_action_is_ignored() {
        assertNull(SharedText.from(share("text/plain", "x", Intent.ACTION_VIEW)))
    }

    @Test
    fun share_relaunched_from_recents_is_ignored() {
        val old = share("text/plain", "x").addFlags(Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY)
        assertNull(SharedText.from(old))
    }

    @Test
    fun null_intent_is_ignored() {
        assertNull(SharedText.from(null))
    }
}
