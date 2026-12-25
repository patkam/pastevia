package com.pastevia.app

import android.content.Intent
import android.net.Uri

object WebLink {
    fun intent(url: String): Intent? {
        val uri = Uri.parse(url)
        if (uri.scheme != "https" || uri.host.isNullOrEmpty()) return null
        return Intent(Intent.ACTION_VIEW, uri).addCategory(Intent.CATEGORY_BROWSABLE)
    }
}
