package io.pocod.companion

import java.io.BufferedReader
import java.io.InputStreamReader
import java.util.concurrent.TimeUnit
import kotlin.system.exitProcess

/**
 * Runs inside Shizuku's privileged shell process (uid 2000).
 * Executes `pocod` deployment, daemon startup, and CLI IPC commands
 * without being blocked by SELinux untrusted_app restrictions.
 */
class PocodShellService : IPocodShellService.Stub() {

    override fun destroy() {
        exitProcess(0)
    }

    override fun exec(command: String): String {
        val process = ProcessBuilder("sh", "-c", command)
            .redirectErrorStream(true)
            .start()

        val output = StringBuilder()
        BufferedReader(InputStreamReader(process.inputStream, Charsets.UTF_8)).use { reader ->
            var line = reader.readLine()
            while (line != null) {
                output.append(line).append('\n')
                line = reader.readLine()
            }
        }

        val finished = process.waitFor(10, TimeUnit.SECONDS)
        if (!finished) {
            process.destroyForcibly()
            throw IllegalStateException("Command timed out: $command")
        }

        val exitCode = process.exitValue()
        val text = output.toString().trim()
        if (exitCode != 0) {
            val detail = if (text.isNotEmpty()) text else "exit code $exitCode"
            throw IllegalStateException(detail)
        }
        return text
    }
}
