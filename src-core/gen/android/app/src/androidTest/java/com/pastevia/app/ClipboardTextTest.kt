package com.pastevia.app

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class ClipboardTextTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    @Test
    fun read_without_focus_is_refused_as_empty() {
        val clip = ClipboardText(context)
        clip.write("pv19-background")
        assertNull(clip.read())
    }
}
