package io.pocod.companion

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.res.ColorStateList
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
    private lateinit var shizuku: ShizukuBridge

    private lateinit var tvBadge: TextView
    private lateinit var tvShizukuState: TextView
    private lateinit var tvProfile: TextView
    private lateinit var tvProfileSub: TextView
    private lateinit var tvTemp: TextView
    private lateinit var tvThermalState: TextView
    private lateinit var tvHz: TextView
    private lateinit var tvHzSub: TextView
    private lateinit var tvFg: TextView
    private lateinit var tvBuild: TextView
    private lateinit var tvDebloatCount: TextView
    private lateinit var tvUptime: TextView
    private lateinit var tvOutput: TextView
    private lateinit var tvSetupCmd: TextView

    private lateinit var btnBalanced: MaterialButton
    private lateinit var btnGaming: MaterialButton
    private lateinit var btnSaver: MaterialButton

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_main)

        tvBadge = findViewById(R.id.tvConnectionBadge)
        tvShizukuState = findViewById(R.id.tvShizukuState)
        tvProfile = findViewById(R.id.tvProfile)
        tvProfileSub = findViewById(R.id.tvProfileSub)
        tvTemp = findViewById(R.id.tvTemp)
        tvThermalState = findViewById(R.id.tvThermalState)
        tvHz = findViewById(R.id.tvHz)
        tvHzSub = findViewById(R.id.tvHzSub)
        tvFg = findViewById(R.id.tvFg)
        tvBuild = findViewById(R.id.tvBuild)
        tvDebloatCount = findViewById(R.id.tvDebloatCount)
        tvUptime = findViewById(R.id.tvUptime)
        tvOutput = findViewById(R.id.tvOutput)
        tvSetupCmd = findViewById(R.id.tvSetupCmd)

        btnBalanced = findViewById(R.id.btnProfileBalanced)
        btnGaming = findViewById(R.id.btnProfileGaming)
        btnSaver = findViewById(R.id.btnProfileSaver)

        shizuku = ShizukuBridge(this) {
            runOnUiThread {
                if (isFinishing || isDestroyed) return@runOnUiThread
                renderShizukuState()
                if (shizuku.isReady()) {
                    refreshStatus()
                }
            }
        }
        shizuku.register()
        renderShizukuState()

        findViewById<MaterialButton>(R.id.btnShizukuPerm).setOnClickListener {
            when (shizuku.state()) {
                ShizukuBridge.State.NOT_RUNNING -> {
                    tvOutput.text = "Shizuku belum aktif. Buka aplikasi Shizuku dan aktifkan Wireless Debugging terlebih dahulu."
                }
                ShizukuBridge.State.NEEDS_PERMISSION -> shizuku.requestPermission()
                ShizukuBridge.State.CONNECTING -> {
                    shizuku.bindIfNeeded()
                    tvOutput.text = "Menghubungkan ke Shizuku UserService (uid 2000)..."
                }
                ShizukuBridge.State.READY -> {
                    Toast.makeText(this, "Shizuku sudah siap (uid 2000)", Toast.LENGTH_SHORT).show()
                    refreshStatus()
                }
            }
        }

        findViewById<MaterialButton>(R.id.btnDeployStart).setOnClickListener {
            deployAndStartDaemon()
        }

        btnBalanced.setOnClickListener {
            runAction("profile balanced", "profile balanced") { PocodIpcClient.setProfile("balanced") }
        }
        btnGaming.setOnClickListener {
            runAction("profile gaming", "profile gaming") { PocodIpcClient.setProfile("gaming") }
        }
        btnSaver.setOnClickListener {
            runAction("profile saver", "profile saver") { PocodIpcClient.setProfile("saver") }
        }

        findViewById<MaterialButton>(R.id.btnRefresh).setOnClickListener { refreshStatus() }
        findViewById<MaterialButton>(R.id.btnReload).setOnClickListener {
            runAction("reload", "reload") { PocodIpcClient.reloadConfig() }
        }
        findViewById<MaterialButton>(R.id.btnDryRun).setOnClickListener {
            runAction("debloat dry-run", "debloat --dry-run") { PocodIpcClient.debloat(dryRun = true) }
        }
        findViewById<MaterialButton>(R.id.btnDebloatApply).setOnClickListener {
            confirmAction(
                "Jalankan Debloat?",
                "Daemon akan menonaktifkan/membatasi paket target dari config.toml (dapat dikembalikan via Restore)."
            ) {
                runAction("debloat apply", "debloat") { PocodIpcClient.debloat(dryRun = false) }
            }
        }
        findViewById<MaterialButton>(R.id.btnRestore).setOnClickListener {
            confirmAction(
                "Restore Sistem?",
                "Refresh rate dan seluruh paket yang dinonaktifkan/dibatasi oleh pocod akan dikembalikan."
            ) {
                runAction("restore", "restore") { PocodIpcClient.restore() }
            }
        }
        findViewById<MaterialButton>(R.id.btnStop).setOnClickListener {
            confirmAction(
                "Hentikan Daemon?",
                "pocod akan keluar dengan aman dan mengembalikan refresh rate ke nilai awal."
            ) {
                runAction("stop", "stop") { PocodIpcClient.stop() }
            }
        }
        findViewById<MaterialButton>(R.id.btnEditConfig).setOnClickListener {
            openConfigEditor()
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
        shizuku.unregister()
        executor.shutdownNow()
    }

    private fun renderShizukuState() {
        when (shizuku.state()) {
            ShizukuBridge.State.NOT_RUNNING -> {
                tvShizukuState.text = "TIDAK AKTIF"
                tvShizukuState.setTextColor(ContextCompat.getColor(this, R.color.status_offline))
            }
            ShizukuBridge.State.NEEDS_PERMISSION -> {
                tvShizukuState.text = "IZIN DIPERLUKAN"
                tvShizukuState.setTextColor(ContextCompat.getColor(this, R.color.status_warn))
            }
            ShizukuBridge.State.CONNECTING -> {
                tvShizukuState.text = "MENGHUBUNGKAN..."
                tvShizukuState.setTextColor(ContextCompat.getColor(this, R.color.status_warn))
            }
            ShizukuBridge.State.READY -> {
                tvShizukuState.text = "SIAP"
                tvShizukuState.setTextColor(ContextCompat.getColor(this, R.color.status_online))
            }
        }
    }

    private fun highlightActiveProfile(active: String) {
        val activeBg = ColorStateList.valueOf(ContextCompat.getColor(this, R.color.accent_poco_soft))
        val activeStroke = ColorStateList.valueOf(ContextCompat.getColor(this, R.color.accent_poco))
        val activeText = ContextCompat.getColor(this, R.color.accent_poco)

        val idleBg = ColorStateList.valueOf(ContextCompat.getColor(this, android.R.color.transparent))
        val idleStroke = ColorStateList.valueOf(ContextCompat.getColor(this, R.color.stroke_subtle))
        val idleText = ContextCompat.getColor(this, R.color.text_primary)

        val map = listOf(
            "balanced" to btnBalanced,
            "gaming" to btnGaming,
            "saver" to btnSaver,
        )
        for ((name, btn) in map) {
            val isActive = name == active.lowercase(Locale.ROOT)
            btn.backgroundTintList = if (isActive) activeBg else idleBg
            btn.strokeColor = if (isActive) activeStroke else idleStroke
            btn.setTextColor(if (isActive) activeText else idleText)
        }
    }

    private fun deployAndStartDaemon() {
        if (!shizuku.isReady()) {
            if (shizuku.isBinderAlive() && !shizuku.hasPermission()) {
                shizuku.requestPermission()
            } else {
                tvOutput.text = "Aktifkan dan beri izin Shizuku terlebih dahulu untuk Deploy & Start tanpa PC."
            }
            return
        }

        tvOutput.text = "Mengekstrak binary pocod & config.example.toml ke /data/local/tmp/ ..."
        executor.execute {
            val deployResult = shizuku.deployBundledAssets()
            val startResult = deployResult.mapCatching { deployOut ->
                val started = shizuku.startDaemon().getOrThrow()
                Thread.sleep(900)
                "$deployOut\n$started"
            }

            runOnUiThread {
                if (isFinishing || isDestroyed) return@runOnUiThread
                startResult.onSuccess { msg ->
                    tvOutput.text = "Deploy & start selesai:\n$msg"
                    Toast.makeText(this, "pocod berhasil dijalankan!", Toast.LENGTH_SHORT).show()
                    refreshStatus()
                }.onFailure { err ->
                    tvOutput.text = "Gagal Deploy & Start:\n${err.message}"
                    Toast.makeText(this, "Gagal: ${err.message}", Toast.LENGTH_LONG).show()
                }
            }
        }
    }

    private fun openConfigEditor() {
        if (!shizuku.isReady()) {
            Toast.makeText(this, "Aktifkan & beri izin Shizuku terlebih dahulu", Toast.LENGTH_SHORT).show()
            return
        }

        tvOutput.text = "Membaca /data/local/tmp/config.toml ..."
        executor.execute {
            val loaded = shizuku.readConfig().getOrElse { shizuku.readBundledConfigTemplate() }
            runOnUiThread {
                if (isFinishing || isDestroyed) return@runOnUiThread
                val editor = android.widget.EditText(this).apply {
                    setText(loaded)
                    typeface = android.graphics.Typeface.MONOSPACE
                    textSize = 12f
                    setPadding(32, 24, 32, 24)
                    minLines = 12
                    maxLines = 22
                    isSingleLine = false
                }
                val scroll = android.widget.ScrollView(this).apply {
                    addView(editor)
                }

                val dialog = AlertDialog.Builder(this)
                    .setTitle("Edit /data/local/tmp/config.toml")
                    .setView(scroll)
                    .setPositiveButton("Simpan & Reload") { _, _ ->
                        saveAndReloadConfig(editor.text.toString())
                    }
                    .setNeutralButton("Reset Template", null)
                    .setNegativeButton("Batal", null)
                    .create()

                dialog.setOnShowListener {
                    dialog.getButton(AlertDialog.BUTTON_NEUTRAL).setOnClickListener {
                        editor.setText(shizuku.readBundledConfigTemplate())
                        Toast.makeText(this, "Template terbaru dimuat (belum disimpan)", Toast.LENGTH_SHORT).show()
                    }
                }
                dialog.show()
            }
        }
    }

    private fun saveAndReloadConfig(content: String) {
        tvOutput.text = "Menyimpan config.toml & reload daemon ..."
        executor.execute {
            val res = shizuku.writeConfig(content).mapCatching {
                shizuku.runCliJson("reload").getOrThrow()
            }
            runOnUiThread {
                if (isFinishing || isDestroyed) return@runOnUiThread
                res.onSuccess { json ->
                    tvOutput.text = "config.toml tersimpan.\n${formatResponse(json)}"
                    Toast.makeText(this, "Config disimpan & di-reload!", Toast.LENGTH_SHORT).show()
                    refreshStatus()
                }.onFailure { err ->
                    tvOutput.text = "Gagal menyimpan/reload config:\n${err.message}"
                    Toast.makeText(this, "Gagal: ${err.message}", Toast.LENGTH_LONG).show()
                }
            }
        }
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
        tvBadge.text = "SYNC"
        tvBadge.setTextColor(ContextCompat.getColor(this, R.color.status_warn))
        executor.execute {
            val result = if (shizuku.isReady()) {
                shizuku.runCliJson("status")
            } else {
                PocodIpcClient.status()
            }
            runOnUiThread {
                if (isFinishing || isDestroyed) return@runOnUiThread
                result.onSuccess { json -> renderStatus(json) }
                    .onFailure { err -> renderOffline(err.message ?: "Tidak dapat terhubung") }
            }
        }
    }

    private fun runAction(
        label: String,
        cliArgs: String,
        socketFallback: () -> Result<JSONObject>,
    ) {
        tvOutput.text = "Mengirim perintah: $label ..."
        executor.execute {
            val result = if (shizuku.isReady()) {
                shizuku.runCliJson(cliArgs)
            } else {
                socketFallback()
            }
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

        val rawProfile = json.optString("profile", "-").lowercase(Locale.ROOT)
        val profile = rawProfile.uppercase(Locale.ROOT)
        val temp = if (json.isNull("battery_temp_c")) null else json.optDouble("battery_temp_c")
        val thermal = json.optString("thermal_state", "-").lowercase(Locale.ROOT)
        val hz = if (json.isNull("applied_hz")) null else json.optInt("applied_hz")
        val screenOn = json.optBoolean("screen_on", false)
        val fg = json.optString("foreground_package", "-")
        val build = json.optString("build_incremental", "-")
        val disabledCount = json.optInt("managed_disabled_count", 0)
        val uptime = json.optLong("uptime_secs", 0)

        tvProfile.text = profile
        tvProfileSub.text = when (rawProfile) {
            "gaming" -> "performa"
            "saver" -> "hemat daya"
            else -> "otomatis"
        }
        highlightActiveProfile(rawProfile)

        tvTemp.text = if (temp != null) String.format(Locale.US, "%.1f°C", temp) else "-"
        tvThermalState.text = thermal
        tvThermalState.setTextColor(
            ContextCompat.getColor(
                this,
                if (thermal == "throttled") R.color.status_warn else R.color.status_online
            )
        )

        tvHz.text = if (hz != null) "$hz Hz" else (if (screenOn) "AUTO" else "OFF")
        tvHzSub.text = when {
            thermal == "throttled" -> "thermal cap"
            screenOn -> "layar aktif"
            else -> "layar mati"
        }

        tvFg.text = if (fg == "null" || fg.isBlank()) "-" else fg
        tvBuild.text = if (build == "null" || build.isBlank()) "-" else build
        tvDebloatCount.text = "$disabledCount paket"
        tvUptime.text = formatUptime(uptime)
    }

    private fun renderOffline(reason: String) {
        tvBadge.text = "OFFLINE"
        tvBadge.setTextColor(ContextCompat.getColor(this, R.color.status_offline))
        tvThermalState.setTextColor(ContextCompat.getColor(this, R.color.text_muted))
        val hint = when {
            shizuku.isReady() && (reason.contains("not found", ignoreCase = true) ||
                reason.contains("No such file", ignoreCase = true) ||
                reason.contains("ENOENT", ignoreCase = true)) ->
                "Shizuku siap! Tekan tombol \"Deploy & Start\" di atas untuk memasang & menjalankan daemon pocod."
            reason.contains("ENOENT", ignoreCase = true) ||
                reason.contains("No such file", ignoreCase = true) ->
                "Daemon pocod belum berjalan. Aktifkan Shizuku lalu tekan \"Deploy & Start\", atau jalankan perintah ADB di bawah."
            reason.contains("EACCES", ignoreCase = true) ||
                reason.contains("Permission denied", ignoreCase = true) ->
                "Akses socket diblokir SELinux untuk app biasa. Aktifkan Shizuku agar kontrol berjalan lewat uid 2000."
            else ->
                "Pastikan daemon pocod sudah berjalan di uid 2000."
        }
        val mode = if (shizuku.isReady()) "Shizuku (uid 2000)" else PocodIpcClient.DEFAULT_SOCKET_PATH
        tvOutput.text = "Tidak terhubung ($mode)\n$hint\nDetail: $reason"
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
                            val detail = item.optString("detail", "")
                            if (detail.isNotBlank() && detail != "null") {
                                append("  -> ").append(detail).append('\n')
                            }
                        }
                    }
                }.trimEnd()
            }
            "restored" -> {
                val items = json.optJSONArray("items")
                val count = items?.length() ?: 0
                "Restore selesai ($count paket dikembalikan)."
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
