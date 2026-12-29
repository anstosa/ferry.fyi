package fyi.ferry

import android.app.NotificationChannel
import android.app.NotificationManager
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.AtomicFile
import com.getcapacitor.JSObject
import com.getcapacitor.Plugin
import com.getcapacitor.PluginCall
import com.getcapacitor.PluginMethod
import com.getcapacitor.annotation.CapacitorPlugin
import com.google.firebase.FirebaseApp
import org.json.JSONObject
import java.io.File
import java.io.FileNotFoundException
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

@CapacitorPlugin(name = "NotificationDevice")
class NotificationDevicePlugin : Plugin() {
    private val channelId: String
        get() = context.getString(R.string.push_notification_channel_id)
    private val store: AtomicFile
        get() = AtomicFile(File(context.noBackupFilesDir, "notification-device-v1"))

    // create the shared channel before firebase registration
    override fun load() {
        val manager = context.getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(
            NotificationChannel(channelId, context.getString(R.string.push_notification_channel_name), NotificationManager.IMPORTANCE_HIGH)
        )
    }

    @PluginMethod
    // check configuration and system settings without initializing firebase
    fun status(call: PluginCall) {
        val available = try {
            FirebaseApp.getInstance()
            true
        } catch (_: IllegalStateException) {
            false
        }
        val manager = context.getSystemService(NotificationManager::class.java)
        val channelBlocked = manager.getNotificationChannel(channelId)?.importance == NotificationManager.IMPORTANCE_NONE
        val appBlocked = Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU && !manager.areNotificationsEnabled()
        call.resolve(JSObject().put("available", available).put("blocked", channelBlocked || appBlocked))
    }

    @PluginMethod
    // read the one encrypted installation record
    fun readState(call: PluginCall) {
        try {
            val ciphertext = try {
                store.openRead().use {
                    require(it.channel.size() in MIN_SEALED_BYTES.toLong()..MAX_SEALED_BYTES.toLong())
                    it.readBytes()
                }
            } catch (_: FileNotFoundException) {
                call.resolve(JSObject())
                return
            }
            require(ciphertext.size in MIN_SEALED_BYTES..MAX_SEALED_BYTES)
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.DECRYPT_MODE, key(create = false), GCMParameterSpec(TAG_BYTES * 8, ciphertext, 0, IV_BYTES))
            val value = cipher.doFinal(ciphertext, IV_BYTES, ciphertext.size - IV_BYTES).decodeToString()
            call.resolve(JSObject().put("value", value))
        } catch (_: Exception) {
            call.reject("Notification installation storage unavailable")
        }
    }

    @PluginMethod
    // replace or clear only the bounded installation record
    fun writeState(call: PluginCall) {
        try {
            val value = call.getString("value")
            // permit explicit removal without creating a key
            if (call.data.isNull("value") && call.data.has("value")) {
                store.delete()
                call.resolve()
                return
            }
            val plaintext = requireNotNull(value).encodeToByteArray()
            require(plaintext.size in 2..MAX_STATE_BYTES)
            JSONObject(value)
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.ENCRYPT_MODE, key(create = true))
            require(cipher.iv.size == IV_BYTES)
            val sealed = cipher.iv + cipher.doFinal(plaintext)
            val file = store
            val output = file.startWrite()
            try {
                output.write(sealed)
                output.fd.sync()
                file.finishWrite(output)
            } catch (error: Exception) {
                file.failWrite(output)
                throw error
            }
            call.resolve()
        } catch (_: Exception) {
            call.reject("Notification installation storage unavailable")
        }
    }

    // keep the installation key in the app's android keystore
    private fun key(create: Boolean): SecretKey {
        val keys = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        val existing = keys.getKey(KEY_ALIAS, null) as? SecretKey
        // require the original key when opening ciphertext
        if (existing != null) return existing
        require(create)
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").run {
            init(
                KeyGenParameterSpec.Builder(KEY_ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                    .build()
            )
            generateKey()
        }
    }

    private companion object {
        const val KEY_ALIAS = "fyi.ferry.notification-device.v1"
        const val MAX_STATE_BYTES = 8192
        const val IV_BYTES = 12
        const val TAG_BYTES = 16
        const val MIN_SEALED_BYTES = IV_BYTES + TAG_BYTES + 2
        const val MAX_SEALED_BYTES = IV_BYTES + TAG_BYTES + MAX_STATE_BYTES
    }
}
