package com.pastevia.app

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context

class ClipboardText(context: Context) {
    private val manager = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager

    fun read(): String? {
        val clip = manager.primaryClip ?: return null
        if (clip.itemCount == 0) return null
        return clip.getItemAt(0).text?.toString()
    }

    fun write(text: String) {
        manager.setPrimaryClip(ClipData.newPlainText("Pastevia", text))
    }
}
