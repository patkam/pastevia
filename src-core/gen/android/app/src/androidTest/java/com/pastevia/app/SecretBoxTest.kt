package com.pastevia.app

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import java.io.IOException
import java.security.KeyStore
import kotlin.random.Random
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class SecretBoxTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext
    private val alias = "pastevia-test-" + Random.nextInt(0, Int.MAX_VALUE)
    private val fileName = "$alias.bin"
    private val box = SecretBox(context, alias, fileName)

    @After
    fun cleanUp() {
        File(context.filesDir, fileName).deleteRecursively()
        File(context.filesDir, "$fileName.tmp").delete()
        KeyStore.getInstance("AndroidKeyStore").apply { load(null) }.deleteEntry(alias)
    }

    @Test
    fun round_trips_a_secret() {
        val secret = Random.nextBytes(64)
        box.save(secret)
        assertArrayEquals(secret, box.load())
    }

    @Test
    fun missing_file_loads_null() {
        assertNull(box.load())
    }

    @Test
    fun stored_file_is_not_the_plain_secret() {
        val secret = Random.nextBytes(64)
        box.save(secret)
        val stored = File(context.filesDir, fileName).readBytes()
        val plain = secret.toList()
        assertFalse(stored.toList().windowed(plain.size).any { it == plain })
    }

    @Test
    fun tampered_file_is_refused() {
        box.save(Random.nextBytes(64))
        val file = File(context.filesDir, fileName)
        val bytes = file.readBytes()
        bytes[bytes.size - 1] = (bytes[bytes.size - 1].toInt() xor 1).toByte()
        file.writeBytes(bytes)
        assertThrows(CorruptSecret::class.java) { box.load() }
        assertArrayEquals(bytes, file.readBytes())
    }

    @Test
    fun failed_save_removes_its_temp_file() {
        File(context.filesDir, fileName).mkdir()
        assertThrows(IOException::class.java) { box.save(Random.nextBytes(64)) }
        assertFalse(File(context.filesDir, "$fileName.tmp").exists())
    }
}
