package com.pastevia.app

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context

class ClipboardText(private val context: Context) {
    private val manager = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager

    fun read(): String? {
        val clip = manager.primaryClip ?: return null
        if (clip.itemCount == 0) return null
        return clip.getItemAt(0).coerceToText(context)?.toString()?.takeIf { it.isNotEmpty() }
    }

    fun write(text: String) {
        manager.setPrimaryClip(ClipData.newPlainText("Pastevia", text))
    }
}
