package io.pocod.companion

import android.content.ComponentName
import android.content.Context
import android.content.ServiceConnection
import android.content.pm.PackageManager
import android.os.IBinder
import org.json.JSONObject
import rikka.shizuku.Shizuku
import java.io.File

/**
 * Manages Shizuku availability, permission, UserService binding,
 * asset deployment to `/data/local/tmp`, and IPC via `pocod` CLI (uid 2000).
 */
class ShizukuBridge(
    private val context: Context,
    private val onStateChanged: () -> Unit,
) {
    companion object {
        const val REQUEST_CODE_SHIZUKU = 1007
        const val REMOTE_BIN = "/data/local/tmp/pocod"
        const val REMOTE_CONFIG = "/data/local/tmp/config.toml"
        const val REMOTE_BOOT_LOG = "/data/local/tmp/pocod-boot.log"
    }

    enum class State {
        NOT_RUNNING,
        NEEDS_PERMISSION,
        CONNECTING,
        READY,
    }

    @Volatile
    private var service: IPocodShellService? = null

    @Volatile
    private var bindingInProgress = false

    private val userServiceArgs = Shizuku.UserServiceArgs(
        ComponentName(context.packageName, PocodShellService::class.java.name)
    )
        .daemon(false)
        .processNameSuffix("pocod_shell")
        .debuggable(BuildConfig.DEBUG)
        .version(BuildConfig.VERSION_CODE)

    private val serviceConnection = object : ServiceConnection {
        override fun onServiceConnected(name: ComponentName?, binder: IBinder?) {
            bindingInProgress = false
            service = if (binder != null && binder.pingBinder()) {
                IPocodShellService.Stub.asInterface(binder)
            } else {
                null
            }
            onStateChanged()
        }

        override fun onServiceDisconnected(name: ComponentName?) {
            bindingInProgress = false
            service = null
            onStateChanged()
        }
    }

    private val binderReceivedListener = Shizuku.OnBinderReceivedListener {
        if (hasPermission()) {
            bindIfNeeded()
        }
        onStateChanged()
    }

    private val binderDeadListener = Shizuku.OnBinderDeadListener {
        bindingInProgress = false
        service = null
        onStateChanged()
    }

    private val permissionListener =
        Shizuku.OnRequestPermissionResultListener { requestCode, grantResult ->
            if (requestCode == REQUEST_CODE_SHIZUKU && grantResult == PackageManager.PERMISSION_GRANTED) {
                bindIfNeeded()
            }
            onStateChanged()
        }

    fun register() {
        Shizuku.addBinderReceivedListenerSticky(binderReceivedListener)
        Shizuku.addBinderDeadListener(binderDeadListener)
        Shizuku.addRequestPermissionResultListener(permissionListener)
        if (isBinderAlive() && hasPermission()) {
            bindIfNeeded()
        }
    }

    fun unregister() {
        Shizuku.removeBinderReceivedListener(binderReceivedListener)
        Shizuku.removeBinderDeadListener(binderDeadListener)
        Shizuku.removeRequestPermissionResultListener(permissionListener)
        try {
            if (service != null) {
                Shizuku.unbindUserService(userServiceArgs, serviceConnection, true)
            }
        } catch (_: Throwable) {
        }
        service = null
        bindingInProgress = false
    }

    fun state(): State {
        if (!isBinderAlive()) return State.NOT_RUNNING
        if (!hasPermission()) return State.NEEDS_PERMISSION
        return if (service != null) State.READY else State.CONNECTING
    }

    fun isReady(): Boolean = service != null

    fun isBinderAlive(): Boolean = try {
        Shizuku.pingBinder()
    } catch (_: Throwable) {
        false
    }

    fun hasPermission(): Boolean = try {
        if (Shizuku.isPreV11()) false
        else Shizuku.checkSelfPermission() == PackageManager.PERMISSION_GRANTED
    } catch (_: Throwable) {
        false
    }

    fun requestPermission() {
        if (!isBinderAlive()) return
        if (!hasPermission()) {
            Shizuku.requestPermission(REQUEST_CODE_SHIZUKU)
        } else {
            bindIfNeeded()
        }
    }

    fun bindIfNeeded() {
        if (service != null || bindingInProgress || !isBinderAlive() || !hasPermission()) {
            return
        }
        bindingInProgress = true
        try {
            Shizuku.bindUserService(userServiceArgs, serviceConnection)
        } catch (_: Throwable) {
            bindingInProgress = false
        }
        onStateChanged()
    }

    fun exec(command: String): Result<String> = runCatching {
        val svc = service ?: throw IllegalStateException("Shizuku service belum terhubung")
        svc.exec(command)
    }

    /**
     * Copies bundled `assets/pocod` and `assets/config.example.toml` into `/data/local/tmp/`.
     * Preserves existing `/data/local/tmp/config.toml` if already present.
     */
    fun deployBundledAssets(): Result<String> = runCatching {
        val svc = service ?: throw IllegalStateException("Shizuku belum siap (uid 2000)")
        val stagingDir = context.getExternalFilesDir(null)
            ?: throw IllegalStateException("External files dir tidak tersedia")
        stagingDir.mkdirs()

        val stagedBin = File(stagingDir, "pocod")
        context.assets.open("pocod").use { input ->
            stagedBin.outputStream().use { output -> input.copyTo(output) }
        }

        val stagedCfg = File(stagingDir, "config.example.toml")
        context.assets.open("config.example.toml").use { input ->
            stagedCfg.outputStream().use { output -> input.copyTo(output) }
        }

        val cmd = buildString {
            append("cp '").append(stagedBin.absolutePath).append("' ").append(REMOTE_BIN)
            append(" && chmod 755 ").append(REMOTE_BIN)
            append(" && if [ ! -f ").append(REMOTE_CONFIG).append(" ]; then ")
            append("cp '").append(stagedCfg.absolutePath).append("' ").append(REMOTE_CONFIG)
            append(" && chmod 644 ").append(REMOTE_CONFIG)
            append("; fi")
            append(" && ls -lh ").append(REMOTE_BIN).append(" ").append(REMOTE_CONFIG)
        }
        svc.exec(cmd)
    }

    fun startDaemon(): Result<String> = runCatching {
        val svc = service ?: throw IllegalStateException("Shizuku belum siap (uid 2000)")
        // Ensure binary exists before launching
        svc.exec("test -x $REMOTE_BIN")
        val cmd = "nohup $REMOTE_BIN daemon --config $REMOTE_CONFIG >$REMOTE_BOOT_LOG 2>&1 </dev/null & echo started"
        svc.exec(cmd)
    }

    fun runCliJson(args: String): Result<JSONObject> = runCatching {
        val svc = service ?: throw IllegalStateException("Shizuku belum siap (uid 2000)")
        val raw = svc.exec("$REMOTE_BIN $args")
        val jsonStart = raw.indexOf('{')
        if (jsonStart < 0) {
            throw IllegalStateException(if (raw.isBlank()) "Respon kosong dari pocod" else raw)
        }
        JSONObject(raw.substring(jsonStart))
    }
}
