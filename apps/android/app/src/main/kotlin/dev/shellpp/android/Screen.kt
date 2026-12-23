package dev.shellpp.android

import java.nio.ByteBuffer
import java.nio.ByteOrder

/**
 * The visible screen from the Rust model's snapshot
 * (apps/android/native/src/screen.rs describes the layout).
 */
class Screen private constructor(
    val cols: Int,
    val rows: Int,
    val cursorCol: Int,
    val cursorRow: Int,
    val cursorVisible: Boolean,
    val cursorShape: Int,
    val modes: Int,
    /** The program rang the bell since the last snapshot (D223). */
    val bell: Boolean,
    val background: Int,
    val foreground: Int,
    val cursorColor: Int,
    val cursorText: Int,
    /** ARGB. */
    val selection: Int,
    val scrollOffset: Int,
    val history: Int,
    val wraps: BooleanArray,
    planes: Planes?,
    internal val plain: String?,
    private val widths: CharArray?,
    val combined: Map<Int, String>,
    val waitNanos: Long = 0,
    val rustNanos: Long = 0,
    val evicted: Long = 0,
) {
    private class Planes(val chars: IntArray, val fg: IntArray, val bg: IntArray, val flags: CharArray)

    // Keep the cell API for all screens. Drawing, selection and accessibility
    // operate on the compact string directly, without expanding it.
    private val grid = if (planes != null) lazyOf(planes) else lazy {
        val text = checkNotNull(plain)
        Planes(
            IntArray(text.length) { if (text[it] == ' ') 0 else text[it].code },
            IntArray(text.length) { foreground },
            IntArray(text.length) { background },
            CharArray(text.length),
        )
    }
    val chars: IntArray get() = grid.value.chars
    val fg: IntArray get() = grid.value.fg
    val bg: IntArray get() = grid.value.bg
    /** A Char stores all 16 unsigned flag bits. */
    val flags: CharArray get() = grid.value.flags

    val alternateScreen: Boolean get() = modes and MODE_ALT_SCREEN != 0
    val mouse: Boolean get() = modes and MODE_MOUSE != 0

    fun index(col: Int, row: Int) = row * cols + col

    /** Count columns through the last glyph or decorated blank on this line. */
    internal fun textColumns(row: Int): Int {
        if (widths != null) return widths[row].code
        val begin = row * cols
        var end = begin + cols
        val visible = FLAG_UNDERLINE or FLAG_STRIKEOUT or FLAG_COMBINED
        val cells = grid.value
        while (end > begin && cells.chars[end - 1] == 0 && cells.flags[end - 1].code and visible == 0) end--
        return end - begin
    }

    /** The text of one cell: "" for an empty cell or the right half of a wide one. */
    fun cellText(col: Int, row: Int): String {
        val i = index(col, row)
        if (plain != null) return if (plain[i] == ' ') "" else plain[i].toString()
        if (flags[i].code and FLAG_WIDE_SPACER != 0) return ""
        combined[i]?.let { return it }
        val c = chars[i]
        return if (c == 0) "" else String(Character.toChars(c))
    }

    /** Whether a cell holds a character that ends a word for a double tap. */
    fun isWordEnd(col: Int, row: Int): Boolean {
        val text = cellText(col, row)
        return text.isEmpty() || (text.length == 1 && SEMANTIC_ESCAPE_CHARS.indexOf(text[0]) >= 0)
    }

    /**
     * The text between two cells in reading order: rows joined, a line
     * break after a row that does not wrap, trailing blanks of a row
     * dropped (the desktop's copy rules).
     */
    fun text(fromCol: Int, fromRow: Int, toCol: Int, toRow: Int): String {
        // A selection made on a screen of another size stays inside this one.
        if (cols == 0 || rows == 0) return ""
        val firstRow = fromRow.coerceIn(0, rows - 1)
        val lastRow = toRow.coerceIn(firstRow, rows - 1)
        val firstCol = fromCol.coerceIn(0, cols - 1)
        val lastCol = toCol.coerceIn(0, cols - 1)
        val out = StringBuilder()
        for (row in firstRow..lastRow) {
            val start = if (row == firstRow) firstCol else 0
            val end = if (row == lastRow) lastCol else cols - 1
            val wraps = row < lastRow && this.wraps[row]
            if (plain != null) {
                val first = index(start, row)
                var limit = index(end, row) + 1
                if (!wraps) while (limit > first && plain[limit - 1] == ' ') limit--
                if (limit > first) out.append(plain, first, limit)
            } else {
                val line = StringBuilder()
                for (col in start..end) {
                    val i = index(col, row)
                    if (flags[i].code and FLAG_WIDE_SPACER != 0) continue
                    val t = cellText(col, row)
                    line.append(if (t.isEmpty()) " " else t)
                }
                out.append(if (wraps) line else line.trimEnd())
            }
            if (row < lastRow && !wraps) out.append('\n')
        }
        return out.toString()
    }

    /** Every row's text (tests, the end-to-end check). */
    fun lines(): List<String> = (0 until rows).map { text(0, it, cols - 1, it) }

    /** The screen's logical lines: rows a line wraps over joined. */
    fun logicalLines(): List<String> = text(0, 0, cols - 1, rows - 1).split('\n')

    companion object {
        const val HEADER_BYTES = 44
        const val CELL_BYTES = 14

        const val MODE_APP_CURSOR = 1
        const val MODE_MOUSE = 2
        const val MODE_SGR_MOUSE = 4
        const val MODE_BRACKETED_PASTE = 8
        const val MODE_ALT_SCREEN = 16
        internal const val MODE_PLAIN_ASCII = 32

        const val FLAG_BOLD = 1
        const val FLAG_ITALIC = 2
        const val FLAG_UNDERLINE = 4
        const val FLAG_STRIKEOUT = 8
        const val FLAG_WIDE = 16
        const val FLAG_WIDE_SPACER = 32
        const val FLAG_COMBINED = 64

        /** The desktop's word ends (crates/terminal/src/selection.rs). */
        const val SEMANTIC_ESCAPE_CHARS = ",│`|:\"' ()[]{}<>\t"

        fun parse(bytes: ByteArray): Screen {
            val b = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
            val cols = b.short.toInt() and 0xFFFF
            val rows = b.short.toInt() and 0xFFFF
            val cursorCol = b.short.toInt() and 0xFFFF
            val cursorRow = b.short.toInt() and 0xFFFF
            val cursorVisible = b.get().toInt() != 0
            val cursorShape = b.get().toInt()
            val modes = b.get().toInt()
            val bell = b.get().toInt() != 0
            val background = b.int
            val foreground = b.int
            val cursorColor = b.int
            val cursorText = b.int
            val selection = b.int
            val offset = b.int
            val history = b.int
            val waitNanos = b.int.toLong() and 0xFFFF_FFFFL
            val wraps = BooleanArray(rows) { b.get().toInt() != 0 }
            val cells = rows.toLong() * cols
            if (modes and MODE_PLAIN_ASCII != 0) {
                require(cells + rows * 2 + 12 == b.remaining().toLong()) { "Invalid plain screen size" }
                val plain = String(bytes, b.position(), cells.toInt(), Charsets.US_ASCII)
                b.position(b.position() + cells.toInt())
                val widths = CharArray(rows) { b.char.also { require(it.code <= cols) } }
                return Screen(
                    cols, rows, cursorCol, cursorRow, cursorVisible, cursorShape, modes and MODE_PLAIN_ASCII.inv(), bell,
                    background, foreground, cursorColor, cursorText, selection, offset, history,
                    wraps, null, plain, widths, emptyMap(), waitNanos, b.int.toLong() and 0xFFFF_FFFFL, b.long,
                )
            }
            // The four planes precede the combining table, whose count is mandatory.
            require(cells * CELL_BYTES + 4 <= b.remaining()) { "Incomplete screen grid" }
            val count = cells.toInt()
            val chars = IntArray(count)
            val fg = IntArray(count)
            val bg = IntArray(count)
            val flags = CharArray(count)
            // The views inherit little-endian order and have independent positions.
            b.asIntBuffer().get(chars).get(fg).get(bg)
            b.position(b.position() + count * 12)
            b.asCharBuffer().get(flags)
            b.position(b.position() + count * 2)
            val entries = b.int
            val combined = if (entries == 0) null else HashMap<Int, String>()
            repeat(entries) {
                val col = b.short.toInt() and 0xFFFF
                val row = b.short.toInt() and 0xFFFF
                val length = b.short.toInt() and 0xFFFF
                combined!![row * cols + col] = String(bytes, b.position(), length, Charsets.UTF_8)
                b.position(b.position() + length)
            }
            return Screen(
                cols, rows, cursorCol, cursorRow, cursorVisible, cursorShape, modes, bell,
                background, foreground, cursorColor, cursorText, selection, offset, history,
                wraps, Planes(chars, fg, bg, flags), null, null, combined.orEmpty(), waitNanos,
                if (b.remaining() >= 4) b.int.toLong() and 0xFFFF_FFFFL else 0,
                if (b.remaining() >= 8) b.long else 0,
            )
        }
    }
}
