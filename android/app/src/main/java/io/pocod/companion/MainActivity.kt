package io.pocod.companion

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.os.Bundle
import android.widget.TextView
import android.widget.Toast
import androidx.appcompat.app.AlertDialog
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import com.google.android.material.button.MaterialButton
import org.json.JSONObject
import java.util.Locale
import java.util.concurrent.Executors

class MainActivity : AppCompatActivity() {

    private val executor = Executors.newSingleThreadExecutor()

    private lateinit var tvBadge: TextView
    private lateinit var tvProfile: TextView
    private lateinit var tvTemp: TextView
    private lateinit var tvHz: TextView
    private lateinit var tvDetails: TextView
    private lateinit var tvOutput: TextView
    private lateinit var tvSetupCmd: TextView

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_main)

        tvBadge = findViewById(R.id.tvConnectionBadge)
        tvProfile = findViewById(R.id.tvProfile)
        tvTemp = findViewById(R.id.tvTemp)
        tvHz = findViewById(R.id.tvHz)
        tvDetails = findViewById(R.id.tvDetails)
        tvOutput = findViewById(R.id.tvOutput)
        tvSetupCmd = findViewById(R.id.tvSetupCmd)

        findViewById<MaterialButton>(R.id.btnProfileBalanced).setOnClickListener {
            runIpc("profile=balanced") { PocodIpcClient.setProfile("balanced") }
        }
        findViewById<MaterialButton>(R.id.btnProfileGaming).setOnClickListener {
            runIpc("profile=gaming") { PocodIpcClient.setProfile("gaming") }
        }
        findViewById<MaterialButton>(R.id.btnProfileSaver).setOnClickListener {
            runIpc("profile=saver") { PocodIpcClient.setProfile("saver") }
        }

        findViewById<MaterialButton>(R.id.btnRefresh).setOnClickListener { refreshStatus() }
        findViewById<MaterialButton>(R.id.btnReload).setOnClickListener {
            runIpc("reload") { PocodIpcClient.reloadConfig() }
        }
        findViewById<MaterialButton>(R.id.btnDryRun).setOnClickListener {
            runIpc("debloat dry-run") { PocodIpcClient.debloat(dryRun = true) }
        }
        findViewById<MaterialButton>(R.id.btnDebloatApply).setOnClickListener {
            confirmAction(
                "Jalankan Debloat?",
                "Daemon akan menonaktifkan paket target dari config.toml menggunakan pm disable-user --user 0."
            ) {
                runIpc("debloat apply") { PocodIpcClient.debloat(dryRun = false) }
            }
        }
        findViewById<MaterialButton>(R.id.btnRestore).setOnClickListener {
            confirmAction(
                "Restore Sistem?",
                "Refresh rate dan seluruh paket yang dinonaktifkan oleh pocod akan dikembalikan."
            ) {
                runIpc("restore") { PocodIpcClient.restore() }
            }
        }
        findViewById<MaterialButton>(R.id.btnStop).setOnClickListener {
            confirmAction(
                "Hentikan Daemon?",
                "pocod akan keluar dengan aman dan mengembalikan refresh rate ke nilai awal."
            ) {
                runIpc("stop") { PocodIpcClient.stop() }
            }
        }

        findViewById<MaterialButton>(R.id.btnCopyCmd).setOnClickListener {
            val cb = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
            cb.setPrimaryClip(ClipData.newPlainText("pocod-cmd", tvSetupCmd.text))
            Toast.makeText(this, "Perintah disalin", Toast.LENGTH_SHORT).show()
        }

        refreshStatus()
    }

    override fun onDestroy() {
        super.onDestroy()
        executor.shutdownNow()
    }

    private fun confirmAction(title: String, message: String, onConfirm: () -> Unit) {
        AlertDialog.Builder(this)
            .setTitle(title)
            .setMessage(message)
            .setPositiveButton("Lanjutkan") { _, _ -> onConfirm() }
            .setNegativeButton("Batal", null)
            .show()
    }

    private fun refreshStatus() {
        tvBadge.text = "CHECKING"
        tvBadge.setTextColor(ContextCompat.getColor(this, R.color.status_warn))
        executor.execute {
            val result = PocodIpcClient.status()
            runOnUiThread {
                if (isFinishing || isDestroyed) return@runOnUiThread
                result.onSuccess { json -> renderStatus(json) }
                    .onFailure { err -> renderOffline(err.message ?: "Tidak dapat terhubung") }
            }
        }
    }

    private fun runIpc(label: String, block: () -> Result<JSONObject>) {
        tvOutput.text = "Mengirim perintah: $label ..."
        executor.execute {
            val result = block()
            runOnUiThread {
                if (isFinishing || isDestroyed) return@runOnUiThread
                result.onSuccess { json ->
                    tvOutput.text = formatResponse(json)
                    if (label != "stop") {
                        refreshStatus()
                    } else {
                        renderOffline("Daemon dihentikan")
                    }
                }.onFailure { err ->
                    renderOffline(err.message ?: "Gagal menghubungi daemon")
                }
            }
        }
    }

    private fun renderStatus(json: JSONObject) {
        tvBadge.text = "ONLINE"
        tvBadge.setTextColor(ContextCompat.getColor(this, R.color.status_online))

        val profile = json.optString("profile", "-").uppercase(Locale.ROOT)
        val temp = if (json.isNull("battery_temp_c")) null else json.optDouble("battery_temp_c")
        val thermal = json.optString("thermal_state", "-")
        val hz = if (json.isNull("applied_hz")) null else json.optInt("applied_hz")
        val screenOn = json.optBoolean("screen_on", false)
        val fg = json.optString("foreground_package", "-")
        val build = json.optString("build_incremental", "-")
        val disabledCount = json.optInt("managed_disabled_count", 0)
        val uptime = json.optLong("uptime_secs", 0)

        tvProfile.text = profile
        tvTemp.text = if (temp != null) String.format(Locale.US, "%.1f°C (%s)", temp, thermal) else thermal
        tvHz.text = if (hz != null) "$hz Hz" else (if (screenOn) "AUTO" else "OFF")
        tvDetails.text = buildString {
            append("App foreground : ").append(if (fg == "null" || fg.isBlank()) "-" else fg).append('\n')
            append("Build OTA      : ").append(if (build == "null" || build.isBlank()) "-" else build).append('\n')
            append("Debloat aktif  : ").append(disabledCount).append(" paket\n")
            append("Uptime         : ").append(formatUptime(uptime))
        }
    }

    private fun renderOffline(reason: String) {
        tvBadge.text = "OFFLINE"
        tvBadge.setTextColor(ContextCompat.getColor(this, R.color.status_offline))
        val hint = when {
            reason.contains("ENOENT", ignoreCase = true) ||
                reason.contains("No such file", ignoreCase = true) ->
                "Daemon pocod belum berjalan. Jalankan perintah aktivasi via ADB / Shizuku di bawah."
            reason.contains("EACCES", ignoreCase = true) ||
                reason.contains("Permission denied", ignoreCase = true) ->
                "Akses socket diblokir SELinux untuk app biasa. Gunakan Shizuku atau kontrol langsung lewat `adb shell /data/local/tmp/pocod status`."
            else ->
                "Pastikan daemon pocod sudah berjalan di uid 2000."
        }
        tvOutput.text = "Tidak terhubung ke ${PocodIpcClient.DEFAULT_SOCKET_PATH}\n$hint\nDetail: $reason"
    }

    private fun formatResponse(json: JSONObject): String {
        return when (json.optString("type")) {
            "message" -> json.optString("message")
            "error" -> "ERROR: ${json.optString("message")}"
            "debloat" -> {
                val items = json.optJSONArray("items")
                val mode = if (json.optBoolean("dry_run")) "DRY-RUN" else "APPLY"
                buildString {
                    append("Debloat [$mode] (build=${json.optString("build_incremental")})\n")
                    if (items != null) {
                        for (i in 0 until items.length()) {
                            val item = items.getJSONObject(i)
                            append("- ")
                                .append(item.optString("package"))
                                .append(": ")
                                .append(item.optString("status"))
                                .append('\n')
                        }
                    }
                }.trimEnd()
            }
            "restored" -> {
                val items = json.optJSONArray("items")
                val count = items?.length() ?: 0
                "Restore selesai ($count paket diaktifkan kembali)."
            }
            else -> json.toString(2)
        }
    }

    private fun formatUptime(secs: Long): String {
        val h = secs / 3600
        val m = (secs % 3600) / 60
        val s = secs % 60
        return if (h > 0) "${h}j ${m}m ${s}d" else "${m}m ${s}d"
    }
}
