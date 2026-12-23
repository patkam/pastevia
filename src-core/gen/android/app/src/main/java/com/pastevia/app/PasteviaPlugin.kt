package com.pastevia.app

import android.app.Activity
import android.content.Intent
import android.util.Base64
import android.webkit.WebView
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin

@InvokeArg
class WriteTextArgs {
    lateinit var text: String
}

@InvokeArg
class OpenUrlArgs {
    lateinit var url: String
}

@InvokeArg
class WriteImageArgs {
    lateinit var mime: String
    lateinit var data: String
}

@InvokeArg
class SaveSecretArgs {
    lateinit var secret: IntArray
}

@TauriPlugin
class PasteviaPlugin(private val activity: Activity) : Plugin(activity) {
    private val clipboard by lazy { ClipboardText(activity) }
    private val images by lazy { ClipboardImage(activity) }
    private val secrets by lazy { SecretBox(activity) }

    @Volatile
    private var pending: String? = null

    override fun load(webView: WebView) {
        pending = SharedText.from(activity.intent)
        activity.intent = Intent()
    }

    override fun onNewIntent(intent: Intent) {
        SharedText.from(intent)?.let { pending = it }
    }

    @Command
    fun takeShared(invoke: Invoke) {
        val text = pending
        pending = null
        invoke.resolve(JSObject().put("text", text))
    }

    @Command
    fun readText(invoke: Invoke) {
        try {
            invoke.resolve(JSObject().put("text", clipboard.read()))
        } catch (e: Exception) {
            invoke.reject("unavailable")
        }
    }

    @Command
    fun readTextForSync(invoke: Invoke) {
        try {
            invoke.resolve(JSObject().put("text", clipboard.readForSync()))
        } catch (e: Exception) {
            invoke.reject("unavailable")
        }
    }

    @Command
    fun writeText(invoke: Invoke) {
        try {
            clipboard.write(invoke.parseArgs(WriteTextArgs::class.java).text)
            invoke.resolve()
        } catch (e: Exception) {
            invoke.reject("unavailable")
        }
    }

    @Command
    fun readImage(invoke: Invoke) {
        try {
            val image = images.read()
            invoke.resolve(
                JSObject()
                    .put("mime", image?.first)
                    .put("data", image?.second?.let { Base64.encodeToString(it, Base64.NO_WRAP) }),
            )
        } catch (e: Exception) {
            invoke.reject("unavailable")
        }
    }

    @Command
    fun writeImage(invoke: Invoke) {
        try {
            val args = invoke.parseArgs(WriteImageArgs::class.java)
            images.write(args.mime, Base64.decode(args.data, Base64.NO_WRAP))
            invoke.resolve()
        } catch (e: Exception) {
            invoke.reject("unavailable")
        }
    }

    @Command
    fun openUrl(invoke: Invoke) {
        try {
            activity.startActivity(WebLink.intent(invoke.parseArgs(OpenUrlArgs::class.java).url)!!)
            invoke.resolve()
        } catch (e: Exception) {
            invoke.reject("unavailable")
        }
    }

    @Command
    fun restart(invoke: Invoke) {
        try {
            val launch = activity.packageManager.getLaunchIntentForPackage(activity.packageName)!!
            activity.startActivity(Intent.makeRestartActivityTask(launch.component))
            Runtime.getRuntime().exit(0)
        } catch (e: Exception) {
            invoke.reject("unavailable")
        }
    }

    @Command
    fun loadSecret(invoke: Invoke) {
        try {
            val secret = secrets.load()
            val reply = JSObject()
            reply.put("secret", secret?.let { bytes -> JSArray().apply { bytes.forEach { put(it.toInt() and 0xff) } } })
            invoke.resolve(reply)
        } catch (e: CorruptSecret) {
            invoke.reject("corrupt")
        } catch (e: Exception) {
            invoke.reject("io")
        }
    }

    @Command
    fun saveSecret(invoke: Invoke) {
        try {
            val args = invoke.parseArgs(SaveSecretArgs::class.java)
            secrets.save(ByteArray(args.secret.size) { args.secret[it].toByte() })
            invoke.resolve()
        } catch (e: Exception) {
            invoke.reject("io")
        }
    }
}
