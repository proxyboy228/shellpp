package dev.shellpp.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.nio.ByteBuffer
import java.nio.ByteOrder

/** Builds snapshots in the layout of apps/android/native/src/screen.rs. */
object Snapshots {
    fun of(
        lines: List<String>,
        cols: Int,
        wraps: List<Boolean> = List(lines.size) { false },
        cursor: Pair<Int, Int> = Pair(0, 0),
        modes: Int = 0,
        combined: Map<Pair<Int, Int>, String> = emptyMap(),
        wide: Set<Pair<Int, Int>> = emptySet(),
    ): ByteArray {
        val rows = lines.size
        val extra = combined.entries.sumOf { 6 + it.value.toByteArray().size }
        val b = ByteBuffer.allocate(Screen.HEADER_BYTES + rows + rows * cols * Screen.CELL_BYTES + 4 + extra)
            .order(ByteOrder.LITTLE_ENDIAN)
        b.putShort(cols.toShort()).putShort(rows.toShort())
        b.putShort(cursor.first.toShort()).putShort(cursor.second.toShort())
        b.put(1).put(0).put(modes.toByte()).put(0)
        b.putInt(0x101010).putInt(0xDDDDDD).putInt(0x2EC4A6).putInt(0x101010)
        b.putInt(0x4D2EC4A6).putInt(0).putInt(0).putInt(0)
        for (w in wraps) b.put(if (w) 1 else 0)
        for (line in lines) {
            val points = line.codePoints().toArray()
            for (col in 0 until cols) {
                val c = points.getOrElse(col) { 0 }
                b.putInt(if (c == ' '.code) 0 else c)
            }
        }
        repeat(rows * cols) { b.putInt(0xDDDDDD) }
        repeat(rows * cols) { b.putInt(0x101010) }
        for (row in lines.indices) {
            for (col in 0 until cols) {
                var flags = 0
                if (Pair(col, row) in wide) flags = flags or Screen.FLAG_WIDE
                if (Pair(col - 1, row) in wide) flags = flags or Screen.FLAG_WIDE_SPACER
                if (Pair(col, row) in combined) flags = flags or Screen.FLAG_COMBINED
                b.putShort(flags.toShort())
            }
        }
        b.putInt(combined.size)
        for ((cell, text) in combined) {
            val bytes = text.toByteArray()
            b.putShort(cell.first.toShort()).putShort(cell.second.toShort()).putShort(bytes.size.toShort())
            b.put(bytes)
        }
        return b.array()
    }
}

class ScreenTest {
    @Test
    fun compactWidthsUseBothBytesAndRejectOversizedRows() {
        val cols = 300
        val start = Screen.HEADER_BYTES + 1
        val bytes = ByteBuffer.allocate(start + cols + 2 + 12).order(ByteOrder.LITTLE_ENDIAN)
        bytes.put(Snapshots.of(listOf(""), cols, modes = Screen.MODE_PLAIN_ASCII), 0, start)
        bytes.put(ByteArray(cols) { 65 }).putShort(cols.toShort()).putInt(-1).putLong(0x1234_5678_89AB_CDEFL)
        val frame = Screen.parse(bytes.array())
        assertEquals(cols, frame.textColumns(0))
        assertEquals(0xFFFF_FFFFL, frame.rustNanos)
        assertEquals(0x1234_5678_89AB_CDEFL, frame.evicted)
        assertThrows(IllegalArgumentException::class.java) { Screen.parse(ByteArray(Screen.HEADER_BYTES - 1)) }
        assertThrows(IllegalArgumentException::class.java) { Screen.parse(bytes.array().copyOf(Screen.HEADER_BYTES)) }
        bytes.putShort(start + cols, (cols + 1).toShort())
        assertThrows(IllegalArgumentException::class.java) { Screen.parse(bytes.array()) }
    }

    @Test
    fun plainScreenMatchesTheFullGridForCopyCursorColorsAndWrappedRows() {
        val lines = listOf("!a ~ ", "8    ", "     ")
        val reference = Snapshots.of(lines, 5, listOf(true, false, false), 1 to 1, Screen.MODE_MOUSE)
        val full = Screen.parse(reference)
        val start = Screen.HEADER_BYTES + lines.size
        val bytes = ByteBuffer.allocate(start + 15 + 6 + 12).order(ByteOrder.LITTLE_ENDIAN)
        bytes.put(reference, 0, start)
        bytes.put(10, (Screen.MODE_MOUSE or Screen.MODE_PLAIN_ASCII).toByte())
        bytes.put(lines.joinToString("").toByteArray(Charsets.US_ASCII))
        bytes.putShort(4).putShort(1).putShort(0)
        bytes.putInt(123456).putLong(12345678901L)
        val packed = Screen.parse(bytes.array())
        assertEquals(123456L, packed.rustNanos)
        assertEquals(12345678901L, packed.evicted)
        assertEquals(full.modes, packed.modes)
        assertEquals(full.cursorCol to full.cursorRow, packed.cursorCol to packed.cursorRow)
        assertEquals(full.cursorVisible to full.cursorShape, packed.cursorVisible to packed.cursorShape)
        assertEquals(full.cursorColor to full.cursorText, packed.cursorColor to packed.cursorText)
        assertEquals(full.selection, packed.selection)
        assertEquals(full.logicalLines(), packed.logicalLines())
        for (row in lines.indices) {
            assertEquals(full.textColumns(row), packed.textColumns(row))
            for (col in 0 until 5) {
                assertEquals(full.cellText(col, row), packed.cellText(col, row))
                assertEquals(full.isWordEnd(col, row), packed.isWordEnd(col, row))
                for (endRow in row..lines.lastIndex) for (endCol in 0 until 5) {
                    assertEquals(full.text(col, row, endCol, endRow), packed.text(col, row, endCol, endRow))
                }
            }
        }
        assertTrue(full.chars.contentEquals(packed.chars))
        assertTrue(full.flags.contentEquals(packed.flags))
        assertTrue(full.fg.contentEquals(packed.fg))
        assertTrue(full.bg.contentEquals(packed.bg))
        assertThrows(IllegalArgumentException::class.java) { Screen.parse(bytes.array().copyOf(bytes.capacity() - 1)) }
        bytes.putShort(start + 15, 6)
        assertThrows(IllegalArgumentException::class.java) { Screen.parse(bytes.array()) }
    }

    @Test
    fun emojiSequenceAndWideCharacterKeepTheirPositionsAndSelection() {
        val emoji = "👩\u200d💻"
        val screen = Screen.parse(
            Snapshots.of(
                listOf("漢 👩 !"), 5, cursor = 4 to 0,
                combined = mapOf((2 to 0) to emoji),
                wide = setOf(0 to 0, 2 to 0),
            ),
        )
        assertEquals(null, screen.plain)
        assertEquals("漢$emoji!", screen.text(0, 0, 4, 0))
        assertEquals(emoji, screen.text(2, 0, 3, 0))
        assertEquals("", screen.cellText(3, 0))
        assertEquals("!", screen.cellText(screen.cursorCol, screen.cursorRow))
    }

    @Test
    fun timingUsesNearestRankAndCountsRedrawsSeparately() {
        val frame = Screen.parse(Snapshots.of(listOf("test"), 4))
        FrameTiming.reset(percentiles = true)
        try {
            for (value in 20L downTo 1L) {
                FrameTiming.snapshot(3000 * value, frame, 1000 * value, 64)
                FrameTiming.drawn(5000 * value, 4000 * value, fresh = value != 1L)
                FrameTiming.scrolled(7000 * value)
            }
            val report = FrameTiming.report()
            assertEquals(57L, report["snapshotP95Us"])
            assertEquals(60L, report["snapshotMaxUs"])
            assertEquals(38L, report["parseP95Us"])
            assertEquals(95L, report["drawP95Us"])
            assertEquals(76L, report["textP95Us"])
            assertEquals(133L, report["scrollP95Us"])
            assertEquals(20L, report["draws"])
            assertEquals(19L, report["freshFrames"])
        } finally {
            FrameTiming.reset()
        }
    }

    @Test
    fun newOutputSurvivesFullHistoryAndTabReattachmentUntilJumpToLatest() {
        fun frame(offset: Int, evicted: Long): Screen {
            val grid = Snapshots.of(listOf("row"), cols = 4)
            val bytes = ByteBuffer.allocate(grid.size + 12).order(ByteOrder.LITTLE_ENDIAN)
            bytes.put(grid).putInt(0).putLong(evicted)
            bytes.putInt(32, offset).putInt(36, 2000)
            return Screen.parse(bytes.array())
        }
        val indicator = ScrollbackIndicator()
        val states = mutableListOf<Pair<Boolean, Boolean>>()
        indicator.onChange = { visible, unread -> states.add(visible to unread) }
        val full = frame(0, 10)
        val up = frame(5, 10)
        val appended = frame(6, 11)
        indicator.update(null, full)
        indicator.update(full, up)
        assertEquals(true to false, states.last())
        indicator.update(up, appended)
        assertEquals(true to true, states.last())
        indicator.onChange = null
        states.clear()
        indicator.onChange = { visible, unread -> states.add(visible to unread) }
        assertEquals(true to true, states.single())
        indicator.update(appended, frame(0, 11))
        assertEquals(false to false, states.last())
    }

    @Test
    fun unalignedGridPreservesAllBitsAndTheCombinedTextAfterIt() {
        val bytes = Snapshots.of(listOf("xae"), cols = 3, combined = mapOf(Pair(2, 0) to "e\u0301"))
        ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN).apply {
            val first = Screen.HEADER_BYTES + 1
            putInt(first, 0x1F680)
            putInt(first + 3 * 4, 0xFFA0B1C2.toInt())
            putInt(first + 3 * 8, 0x80F0D0E0.toInt())
            putShort(first + 3 * 12, 0x8001.toShort())
        }
        val screen = Screen.parse(bytes)
        assertEquals(0x1F680, screen.chars[0])
        assertEquals(0xFFA0B1C2.toInt(), screen.fg[0])
        assertEquals(0x80F0D0E0.toInt(), screen.bg[0])
        assertEquals(0x8001, screen.flags[0].code)
        assertEquals("a", screen.cellText(1, 0))
        assertEquals(Screen.FLAG_COMBINED, screen.flags[2].code)
        assertEquals("e\u0301", screen.cellText(2, 0))
    }

    @Test
    fun incompleteGridIsRejectedBeforeAllocatingCellArrays() {
        val bytes = Snapshots.of(listOf("x"), cols = 1)
        assertThrows(IllegalArgumentException::class.java) { Screen.parse(bytes.copyOf(bytes.size - 1)) }
        ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN).putShort(0, 0xFFFF.toShort())
        assertThrows(IllegalArgumentException::class.java) { Screen.parse(bytes) }
    }

    @Test
    fun aSnapshotReadsBack() {
        val bytes = Snapshots.of(
            listOf("ab  ", "e   "), cols = 4, cursor = Pair(1, 1),
            modes = Screen.MODE_ALT_SCREEN or Screen.MODE_MOUSE,
            combined = mapOf(Pair(0, 1) to "é"),
        )
        val screen = Screen.parse(bytes)
        assertEquals(4, screen.cols)
        assertEquals(2, screen.rows)
        assertEquals(Pair(1, 1), Pair(screen.cursorCol, screen.cursorRow))
        assertTrue(screen.alternateScreen)
        assertTrue(screen.mouse)
        assertEquals(0x4D2EC4A6, screen.selection)
        assertEquals("a", screen.cellText(0, 0))
        assertEquals("", screen.cellText(2, 0))
        assertEquals("é", screen.cellText(0, 1))
        assertEquals(listOf("ab", "é"), screen.lines())
    }

    @Test
    fun textJoinsWrappedRowsAndDropsTrailingBlanks() {
        val screen = Screen.parse(
            Snapshots.of(listOf("echo", " ok ", "next"), cols = 4, wraps = listOf(true, false, false)),
        )
        assertEquals("echo ok\nnext", screen.text(0, 0, 3, 2))
        assertEquals(listOf("echo ok", "next"), screen.logicalLines())
        assertEquals("ho ok", screen.text(2, 0, 3, 1))
    }

    @Test
    fun textOutsideTheScreenStaysInsideIt() {
        val screen = Screen.parse(Snapshots.of(listOf("ab", "cd"), cols = 2))
        assertEquals("ab\ncd", screen.text(-3, -1, 9, 7))
        assertEquals("d", screen.text(1, 1, 5, 1))
    }

    @Test
    fun aWideCharacterIsOneCharacterOfText() {
        val screen = Screen.parse(Snapshots.of(listOf("漢 x"), cols = 4, wide = setOf(Pair(0, 0))))
        assertEquals("漢", screen.cellText(0, 0))
        assertEquals("", screen.cellText(1, 0))
        assertFalse(screen.isWordEnd(0, 0))
    }
}
