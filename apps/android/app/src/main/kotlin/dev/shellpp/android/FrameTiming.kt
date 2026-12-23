package dev.shellpp.android

/**
 * How long the terminal takes per frame (plan of run 16, 3.3; D224): the
 * snapshot (the Rust copy of the screen and its parse here) on the pump
 * thread, and the drawing in onDraw. Only SnapshotTimingTest opts into
 * retaining duration samples. No terminal text is recorded.
 */
object FrameTiming {
    private val lock = Any()
    private var snapshots = 0L
    private var snapshotNanos = 0L
    private var snapshotMax = 0L
    private var nativeNanos = 0L
    private var waitNanos = 0L
    private var rustNanos = 0L
    private var snapshotBytes = 0L
    private var textNanos = 0L
    private var scrollNanos = 0L
    private var scrolls = 0L
    private var cells = 0L
    private var draws = 0L
    private var drawNanos = 0L
    private var drawMax = 0L
    private var slowSnapshots = 0L
    private var slowDraws = 0L
    private var freshFrames = 0L
    private var plainSnapshots = 0L
    private var columns = 0
    private var rows = 0
    private var resizes = 0L
    private var profile: Profile? = null

    private class Durations {
        private var values = LongArray(256)
        private var size = 0

        fun add(nanos: Long) {
            if (size == values.size) values = values.copyOf(size * 2)
            values[size++] = nanos
        }

        // Nearest rank over every observation, rounded down to microseconds.
        fun p95Us(): Long {
            if (size == 0) return 0
            val sorted = values.copyOf(size)
            sorted.sort()
            return sorted[size - size / 20 - 1] / 1000
        }
    }

    private class Profile {
        val snapshot = Durations()
        val waitForModel = Durations()
        val rustCopy = Durations()
        val jni = Durations()
        val parse = Durations()
        val draw = Durations()
        val text = Durations()
        val scroll = Durations()
    }

    fun snapshot(nanos: Long, screen: Screen, native: Long, bytes: Int) = synchronized(lock) {
        if (snapshots > 0 && (screen.cols != columns || screen.rows != rows)) resizes++
        columns = screen.cols
        rows = screen.rows
        if (screen.plain != null) plainSnapshots++
        profile?.let {
            it.snapshot.add(nanos)
            it.waitForModel.add(screen.waitNanos)
            it.rustCopy.add((screen.rustNanos - screen.waitNanos).coerceAtLeast(0))
            it.jni.add((native - screen.rustNanos).coerceAtLeast(0))
            it.parse.add(nanos - native)
        }
        snapshots += 1
        if (nanos > 2_000_000L) slowSnapshots++
        snapshotNanos += nanos
        snapshotMax = maxOf(snapshotMax, nanos)
        nativeNanos += native
        waitNanos += screen.waitNanos
        rustNanos += screen.rustNanos
        snapshotBytes += bytes
        cells += screen.cols * screen.rows
    }

    fun scrolled(nanos: Long) = synchronized(lock) {
        profile?.scroll?.add(nanos)
        scrolls += 1
        scrollNanos += nanos
    }

    fun drawn(nanos: Long, text: Long, fresh: Boolean = true) = synchronized(lock) {
        profile?.draw?.add(nanos)
        profile?.text?.add(text)
        if (fresh) freshFrames++
        textNanos += text
        draws += 1
        if (nanos > 8_000_000L) slowDraws++
        drawNanos += nanos
        drawMax = maxOf(drawMax, nanos)
    }

    fun reset(percentiles: Boolean = false) = synchronized(lock) {
        profile = if (percentiles) Profile() else null
        freshFrames = 0
        plainSnapshots = 0
        columns = 0
        rows = 0
        resizes = 0
        snapshots = 0
        snapshotNanos = 0
        snapshotMax = 0
        nativeNanos = 0
        waitNanos = 0
        rustNanos = 0
        snapshotBytes = 0
        textNanos = 0
        scrollNanos = 0
        scrolls = 0
        cells = 0
        draws = 0
        drawNanos = 0
        drawMax = 0
        slowSnapshots = 0
        slowDraws = 0
    }

    /** The counts and times since [reset], in microseconds. */
    fun report(): Map<String, Long> = synchronized(lock) {
        val stats = mutableMapOf<String, Long>(
            "snapshots" to snapshots,
            "plainSnapshots" to plainSnapshots,
            "freshFrames" to freshFrames,
            "cols" to columns.toLong(),
            "rows" to rows.toLong(),
            "resizes" to resizes,
            "snapshotsOver2ms" to slowSnapshots,
            "drawsOver8ms" to slowDraws,
            "snapshotAvgUs" to if (snapshots == 0L) 0 else snapshotNanos / snapshots / 1000,
            // Native includes JNI and lock wait. Parse is the remainder of snapshot.
            "nativeAvgUs" to if (snapshots == 0L) 0 else nativeNanos / snapshots / 1000,
            "lockWaitAvgUs" to if (snapshots == 0L) 0 else waitNanos / snapshots / 1000,
            "parseAvgUs" to if (snapshots == 0L) 0 else (snapshotNanos - nativeNanos) / snapshots / 1000,
            // Boundary overhead also covers the session lookup and thread scheduling.
            "jniOverheadAvgUs" to if (snapshots == 0L) 0 else (nativeNanos - rustNanos).coerceAtLeast(0) / snapshots / 1000,
            "rustCopyAvgUs" to if (snapshots == 0L) 0 else (rustNanos - waitNanos).coerceAtLeast(0) / snapshots / 1000,
            "bytesPerSnapshot" to if (snapshots == 0L) 0 else snapshotBytes / snapshots,
            "textAvgUs" to if (draws == 0L) 0 else textNanos / draws / 1000,
            "scrolls" to scrolls,
            "scrollAvgUs" to if (scrolls == 0L) 0 else scrollNanos / scrolls / 1000,
            "snapshotMaxUs" to snapshotMax / 1000,
            "cellsPerSnapshot" to if (snapshots == 0L) 0 else cells / snapshots,
            "draws" to draws,
            "drawAvgUs" to if (draws == 0L) 0 else drawNanos / draws / 1000,
            "drawMaxUs" to drawMax / 1000,
        )
        profile?.let {
            stats["snapshotP95Us"] = it.snapshot.p95Us()
            stats["lockWaitP95Us"] = it.waitForModel.p95Us()
            stats["rustCopyP95Us"] = it.rustCopy.p95Us()
            stats["jniOverheadP95Us"] = it.jni.p95Us()
            stats["parseP95Us"] = it.parse.p95Us()
            stats["drawP95Us"] = it.draw.p95Us()
            stats["textP95Us"] = it.text.p95Us()
            stats["scrollP95Us"] = it.scroll.p95Us()
        }
        stats
    }
}
