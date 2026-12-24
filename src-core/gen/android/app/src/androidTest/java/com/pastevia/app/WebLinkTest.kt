package com.pastevia.app

import android.content.Intent
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class WebLinkTest {
    @Test
    fun https_link_opens_in_a_browser() {
        val url = "https://account.example.com/v1/login/abcdefghijklmnop/go"
        val intent = WebLink.intent(url)!!
        assertEquals(Intent.ACTION_VIEW, intent.action)
        assertEquals(setOf(Intent.CATEGORY_BROWSABLE), intent.categories)
        assertEquals(url, intent.dataString)
    }

    @Test
    fun other_links_are_refused() {
        val links = listOf("", "https://", "http://example.com", "intent://x#Intent;end", "file:///sdcard/x", "tel:1")
        for (link in links) assertNull(link, WebLink.intent(link))
    }
}
