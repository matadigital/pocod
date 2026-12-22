package io.pocod.companion

import android.net.LocalSocket
import android.net.LocalSocketAddress
import org.json.JSONObject
import java.io.BufferedReader
import java.io.InputStreamReader
import java.io.OutputStreamWriter
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/**
 * Lightweight NDJSON IPC client communicating with `pocod` over Unix Domain Socket.
 */
object PocodIpcClient {
    const val DEFAULT_SOCKET_PATH = "/data/local/tmp/pocod.sock"
    private const val TIMEOUT_MS = 3500L

    fun send(request: JSONObject, socketPath: String = DEFAULT_SOCKET_PATH): Result<JSONObject> {
        val pool = Executors.newSingleThreadExecutor()
        return try {
            val future = pool.submit<JSONObject> {
                LocalSocket().use { socket ->
                    val address = LocalSocketAddress(socketPath, LocalSocketAddress.Namespace.FILESYSTEM)
                    socket.connect(address)
                    socket.soTimeout = TIMEOUT_MS.toInt()

                    val writer = OutputStreamWriter(socket.outputStream, Charsets.UTF_8)
                    writer.write(request.toString())
                    writer.write("\n")
                    writer.flush()

                    val reader = BufferedReader(InputStreamReader(socket.inputStream, Charsets.UTF_8))
                    val line = reader.readLine()
                        ?: throw IllegalStateException("Empty response from daemon")
                    JSONObject(line)
                }
            }
            Result.success(future.get(TIMEOUT_MS, TimeUnit.MILLISECONDS))
        } catch (err: Throwable) {
            val cause = err.cause ?: err
            Result.failure(cause)
        } finally {
            pool.shutdownNow()
        }
    }

    fun status(): Result<JSONObject> = send(JSONObject().put("cmd", "status"))

    fun setProfile(profile: String): Result<JSONObject> =
        send(JSONObject().put("cmd", "set_profile").put("profile", profile))

    fun reloadConfig(): Result<JSONObject> = send(JSONObject().put("cmd", "reload_config"))

    fun debloat(dryRun: Boolean): Result<JSONObject> =
        send(JSONObject().put("cmd", "debloat").put("dry_run", dryRun))

    fun restore(): Result<JSONObject> = send(JSONObject().put("cmd", "restore"))

    fun stop(): Result<JSONObject> = send(JSONObject().put("cmd", "stop"))
}
