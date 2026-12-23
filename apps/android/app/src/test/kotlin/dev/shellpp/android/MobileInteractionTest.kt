package dev.shellpp.android

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.w3c.dom.Element
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import javax.xml.parsers.DocumentBuilderFactory

class MobileInteractionTest {
    @Test
    fun mobileFiltersIntersectAndUseTheDesktopFavoriteTag() {
        val tags = listOf("Production", "fAvOrItE", "jump")
        assertEquals(tags, tags.withFavorite(true))
        assertEquals(listOf("Production", "jump"), tags.withFavorite(false))
        assertEquals(listOf("Favorite"), emptyList<String>().withFavorite(true))
        val data = JSONObject().put("tags", JSONArray(tags))
        val record = Record(JSONObject().put("record_id", "id").put("data", data))
        val filters = HostFilter.entries.toSet()
        assertTrue(record.matches(filters, setOf("id")))
        assertFalse(record.matches(filters, setOf("other")))
        data.put("group_id", "group")
        assertFalse(record.matches(filters, setOf("id")))
        assertTrue(record.matches(emptySet(), emptySet()))
        data.remove("tags")
        assertFalse(record.favorite)
        assertFalse(record.matches(setOf(HostFilter.Tagged), emptySet()))
    }

    @Test
    fun doubleRowKeepsGroupsTogetherAndFallsBackOnShortScreens() {
        val groups = XKey.DEFAULT.map { group -> group.map { XKey.ALL.getValue(it) } }
        for (height in listOf(320, 480, 539)) assertEquals(listOf(groups), XKey.rows(groups, true, height))
        assertEquals(listOf(groups), XKey.rows(groups, false, 800))
        val rows = XKey.rows(groups, true, 800)
        assertEquals(2, rows.size)
        assertEquals(groups, rows.flatten())
        assertEquals(1, XKey.rows(groups.take(1), true, 800).size)
        assertTrue(XKey.ALL.getValue("shift") === XKey.Shift)
        assertTrue(XKey.ALL.getValue("latest") === XKey.Latest)
        for (c in 'A'..'Z') assertTrue((XKey.ALL.getValue("^$c") as XKey.Text).ctrl)
    }

    @Test
    fun switchingSessionsClearsEvenALockedModifier() {
        val modifier = StickyModifier()
        modifier.tap(100)
        modifier.tap(200)
        modifier.consume()
        assertTrue(modifier.active)
        modifier.reset()
        assertFalse(modifier.active)
    }

    @Test
    fun searchHitOnlyHighlightsMatchingScreenCoordinates() {
        val hit = SearchHit.parse("[4,1,0,3,200,40,170,38,172,1,45,24,0]")!!
        assertEquals(38..39, hit.span(200, 30, 40, 0))
        assertEquals(0..39, hit.span(200, 30, 40, 1))
        assertEquals(0..1, hit.span(200, 30, 40, 2))
        assertNull(hit.span(200, 30, 40, 3))
        assertNull(hit.span(201, 30, 40, 0))
        assertNull(hit.span(200, 30, 60, 0))
        assertNull(hit.span(200, 0, 40, 0))
        assertNull(SearchHit.parse("[]"))
        val bytes = ByteBuffer.allocate(Screen.HEADER_BYTES + 24 + 24 * 40 * Screen.CELL_BYTES + 16)
            .order(ByteOrder.LITTLE_ENDIAN).putShort(40).putShort(24)
        bytes.putInt(36, 200)
        bytes.putLong(bytes.capacity() - 8, 45)
        assertTrue(hit.matches(Screen.parse(bytes.array())))
        bytes.putLong(bytes.capacity() - 8, 50)
        assertFalse(hit.matches(Screen.parse(bytes.array())))
    }

    @Test
    fun emptyTerminalCellsSkipPaintingOnlyWithoutDecorations() {
        val data = ByteBuffer.allocate(Screen.HEADER_BYTES + 1 + 6 * Screen.CELL_BYTES + 16)
            .order(ByteOrder.LITTLE_ENDIAN).putShort(6).putShort(1)
        val start = Screen.HEADER_BYTES + 1
        assertEquals(0, Screen.parse(data.array()).textColumns(0))
        data.putInt(start, 0x1f642)
        data.putInt(start + 6 * 4, 0x00faecee)
        data.putInt(start + 6 * 8, 0x008499ef)
        val frame = Screen.parse(data.array())
        assertEquals(1, frame.textColumns(0))
        assertEquals(0x1f642, frame.chars[0])
        assertEquals(0x00faecee, frame.fg[0])
        assertEquals(0x008499ef, frame.bg[0])
        for (flag in listOf(Screen.FLAG_UNDERLINE, Screen.FLAG_STRIKEOUT, Screen.FLAG_COMBINED)) {
            data.putShort(start + 6 * 12 + 3 * 2, flag.toShort())
            assertEquals(4, Screen.parse(data.array()).textColumns(0))
        }
    }

    @Test
    fun frameProfilePreservesTheFullBudgetAndSeparatesStages() {
        val bytes = ByteBuffer.allocate(Screen.HEADER_BYTES + 1 + Screen.CELL_BYTES + 8)
            .order(ByteOrder.LITTLE_ENDIAN).putShort(1).putShort(1)
        bytes.putInt(40, 50_000)
        bytes.putInt(bytes.capacity() - 4, 420_000)
        val frame = Screen.parse(bytes.array())
        FrameTiming.reset()
        FrameTiming.snapshot(700_000, frame, 550_000, bytes.capacity())
        FrameTiming.drawn(900_000, 320_000)
        FrameTiming.scrolled(31_000)
        val stats = FrameTiming.report()
        assertEquals(700L, stats["snapshotAvgUs"])
        assertEquals(370L, stats["rustCopyAvgUs"])
        assertEquals(50L, stats["lockWaitAvgUs"])
        assertEquals(130L, stats["jniOverheadAvgUs"])
        assertEquals(150L, stats["parseAvgUs"])
        assertEquals(900L, stats["drawAvgUs"])
        assertEquals(320L, stats["textAvgUs"])
        assertEquals(31L, stats["scrollAvgUs"])
        FrameTiming.snapshot(2_000_000, frame, 550_000, bytes.capacity())
        FrameTiming.snapshot(2_000_001, frame, 550_000, bytes.capacity())
        FrameTiming.drawn(8_000_000, 320_000)
        FrameTiming.drawn(8_000_001, 320_000)
        assertEquals(1L, FrameTiming.report()["snapshotsOver2ms"])
        assertEquals(1L, FrameTiming.report()["drawsOver8ms"])
        FrameTiming.reset()
        assertTrue(FrameTiming.report().values.all { it == 0L })
    }

    @Test
    fun russianResourcesCoverEveryStringAndPreserveFormatArguments() {
        fun read(folder: String): Map<String, Element> {
            val file = File("src/main/res/$folder/strings.xml")
            val root = DocumentBuilderFactory.newInstance().newDocumentBuilder().parse(file).documentElement
            return (0 until root.childNodes.length).mapNotNull { root.childNodes.item(it) as? Element }
                .associateBy { it.getAttribute("name") }
        }
        val en = read("values")
        val ru = read("values-ru")
        assertEquals(en.keys, ru.keys)
        val placeholders = Regex("""%([0-9]+[$])?[ds]""")
        fun args(node: Element) = placeholders.findAll(node.textContent).map { it.value }.sorted().toList()
        for ((key, base) in en) {
            val translated = ru.getValue(key)
            assertEquals(key, base.tagName, translated.tagName)
            assertTrue(key, translated.textContent.isNotBlank())
            if (base.tagName == "plurals") {
                val expected = args(base.getElementsByTagName("item").item(0) as Element)
                val items = translated.getElementsByTagName("item")
                val forms = (0 until items.length).map { items.item(it) as Element }
                assertEquals(key, setOf("one", "few", "many", "other"), forms.map { it.getAttribute("quantity") }.toSet())
                forms.forEach { assertEquals(key, expected, args(it)) }
            } else {
                assertEquals(key, args(base), args(translated))
            }
        }
    }
}
