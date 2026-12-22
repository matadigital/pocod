package io.pocod.companion

import android.content.ComponentName
import android.content.Context
import android.content.ServiceConnection
import android.content.pm.PackageManager
import android.os.IBinder
import org.json.JSONObject
import rikka.shizuku.Shizuku
import rikka.shizuku.ShizukuRemoteProcess
import java.io.BufferedReader
import java.io.File
import java.io.InputStreamReader
import java.lang.reflect.Method
import java.util.concurrent.TimeUnit

/**
 * Manages Shizuku availability, permission, command execution (`uid 2000`),
 * asset deployment to `/data/local/tmp`, and IPC via `pocod` CLI.
 *
 * Uses `Shizuku.newProcess` (via reflection, instant inside Shizuku server) as primary
 * so it never hangs on `MENGHUBUNGKAN...` on HyperOS, with `UserService` as fallback.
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

        private val newProcessMethod: Method? by lazy {
            try {
                Shizuku::class.java.getDeclaredMethod(
                    "newProcess",
                    Array<String>::class.java,
                    Array<String>::class.java,
                    String::class.java,
                ).apply { isAccessible = true }
            } catch (_: Throwable) {
                null
            }
        }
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

        override fun onBindingDied(name: ComponentName?) {
            bindingInProgress = false
            service = null
            onStateChanged()
        }

        override fun onNullBinding(name: ComponentName?) {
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
        if (canUseDirectProcess() || service != null) return State.READY
        return State.CONNECTING
    }

    fun isReady(): Boolean =
        isBinderAlive() && hasPermission() && (canUseDirectProcess() || service != null)

    fun canUseDirectProcess(): Boolean = newProcessMethod != null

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
        if (!isBinderAlive()) {
            throw IllegalStateException("Shizuku tidak aktif")
        }
        if (!hasPermission()) {
            throw IllegalStateException("Izin Shizuku belum diberikan")
        }

        // Fast path: execute directly via Shizuku.newProcess (no UserService hang on HyperOS)
        val method = newProcessMethod
        if (method != null) {
            return@runCatching execDirect(method, command)
        }

        val svc = service ?: throw IllegalStateException("Shizuku UserService belum terhubung")
        svc.exec(command)
    }

    private fun execDirect(method: Method, command: String): String {
        val process = method.invoke(null, arrayOf("sh", "-c", command), null, null) as ShizukuRemoteProcess
        val stdout = StringBuilder()
        val stderr = StringBuilder()

        val outThread = Thread {
            BufferedReader(InputStreamReader(process.inputStream, Charsets.UTF_8)).use { r ->
                var line = r.readLine()
                while (line != null) {
                    stdout.append(line).append('\n')
                    line = r.readLine()
                }
            }
        }
        val errThread = Thread {
            BufferedReader(InputStreamReader(process.errorStream, Charsets.UTF_8)).use { r ->
                var line = r.readLine()
                while (line != null) {
                    stderr.append(line).append('\n')
                    line = r.readLine()
                }
            }
        }
        outThread.start()
        errThread.start()

        val finished = process.waitForTimeout(10, TimeUnit.SECONDS)
        if (!finished) {
            process.destroy()
            throw IllegalStateException("Command timed out: $command")
        }
        outThread.join(1000)
        errThread.join(1000)

        val exitCode = process.exitValue()
        val combined = buildString {
            val o = stdout.toString().trim()
            val e = stderr.toString().trim()
            if (o.isNotEmpty()) append(o)
            if (e.isNotEmpty()) {
                if (isNotEmpty()) append('\n')
                append(e)
            }
        }
        if (exitCode != 0) {
            throw IllegalStateException(if (combined.isNotEmpty()) combined else "exit code $exitCode")
        }
        return combined
    }

    /**
     * Copies bundled `assets/pocod` and `assets/config.example.toml` into `/data/local/tmp/`.
     * Preserves existing `/data/local/tmp/config.toml` if already present.
     */
    fun deployBundledAssets(): Result<String> = runCatching {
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
            append("cp '").append(stagedBin.absolutePath).append("' ").append(REMOTE_BIN).append(".new")
            append(" && chmod 755 ").append(REMOTE_BIN).append(".new")
            append(" && mv -f ").append(REMOTE_BIN).append(".new ").append(REMOTE_BIN)
            append(" && if [ ! -f ").append(REMOTE_CONFIG).append(" ]; then ")
            append("cp '").append(stagedCfg.absolutePath).append("' ").append(REMOTE_CONFIG)
            append(" && chmod 644 ").append(REMOTE_CONFIG)
            append("; fi")
            append(" && ls -lh ").append(REMOTE_BIN).append(" ").append(REMOTE_CONFIG)
        }
        exec(cmd).getOrThrow()
    }

    fun startDaemon(): Result<String> = runCatching {
        exec("test -x $REMOTE_BIN").getOrThrow()
        // Kill any stale pocod instance before starting fresh
        exec("pkill -f '$REMOTE_BIN daemon' 2>/dev/null || true; rm -f /data/local/tmp/pocod.sock $REMOTE_BOOT_LOG")
        val launchCmd =
            "if command -v setsid >/dev/null 2>&1; then " +
                "setsid $REMOTE_BIN daemon --config $REMOTE_CONFIG >$REMOTE_BOOT_LOG 2>&1 </dev/null & " +
                "else " +
                "nohup $REMOTE_BIN daemon --config $REMOTE_CONFIG >$REMOTE_BOOT_LOG 2>&1 </dev/null & " +
                "fi; sleep 1; " +
                "if $REMOTE_BIN status >/dev/null 2>&1; then echo OK_DAEMON_ONLINE; " +
                "else echo DAEMON_NOT_READY; fi"
        val res = exec(launchCmd).getOrThrow()
        if (!res.contains("OK_DAEMON_ONLINE")) {
            val diag = diagnose()
            throw IllegalStateException("Daemon belum merespon status.\n$diag")
        }
        "Daemon aktif (ONLINE)"
    }

    fun diagnose(): String {
        val cmd = buildString {
            append("echo '--- files ---'; ls -la /data/local/tmp/pocod* 2>&1; ")
            append("echo '--- proc ---'; (ps -A 2>/dev/null || ps 2>/dev/null) | grep pocod | grep -v grep || echo 'no pocod process'; ")
            append("echo '--- boot.log ---'; cat $REMOTE_BOOT_LOG 2>&1 || echo '(empty)'; ")
            append("echo '--- pocod.log ---'; tail -n 10 /data/local/tmp/pocod.log 2>&1 || echo '(no log)'")
        }
        return exec(cmd).getOrElse { "diag error: ${it.message}" }
    }

    fun runCliJson(args: String): Result<JSONObject> = runCatching {
        val raw = exec("$REMOTE_BIN $args").getOrThrow()
        val jsonStart = raw.indexOf('{')
        if (jsonStart < 0) {
            throw IllegalStateException(if (raw.isBlank()) "Respon kosong dari pocod" else raw)
        }
        JSONObject(raw.substring(jsonStart))
    }

    fun readBundledConfigTemplate(): String =
        context.assets.open("config.example.toml").bufferedReader(Charsets.UTF_8).use { it.readText() }

    fun readConfig(): Result<String> = runCatching {
        exec("cat $REMOTE_CONFIG").getOrThrow()
    }

    fun writeConfig(content: String): Result<String> = runCatching {
        val b64 = android.util.Base64.encodeToString(
            content.toByteArray(Charsets.UTF_8),
            android.util.Base64.NO_WRAP
        )
        exec("printf '%s' '$b64' | base64 -d > $REMOTE_CONFIG && chmod 644 $REMOTE_CONFIG && echo OK").getOrThrow()
    }
}
