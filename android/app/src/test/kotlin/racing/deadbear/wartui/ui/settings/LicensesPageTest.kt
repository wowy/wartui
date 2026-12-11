package racing.deadbear.wartui.ui.settings

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test

class LicensesPageTest {
    @Test
    fun `notice blocks split once when blank lines run together`() {
        assertEquals(listOf("one", "two"), noticeBlocks("one\n\n\n\ntwo\n"))
    }

    @Test
    fun `notice blocks split when a line holds only whitespace`() {
        assertEquals(listOf("one", "two", "three"), noticeBlocks("one\n   \ntwo\n\t\nthree"))
    }

    @Test
    fun `notice blocks keep lines of a block together when none is blank`() {
        // An entry's ruled header is one block; the indent of a license's text stays.
        val header = "====\nExample License 1.0\n   indented line\n===="

        assertEquals(listOf(header), noticeBlocks(header))
    }

    @Test
    fun `notice blocks drop trailing newlines when text ends with them`() {
        assertEquals(listOf("one", "two"), noticeBlocks("one\n\ntwo\n\n\n"))
    }

    @Test
    fun `notice blocks split the same when lines end in crlf`() {
        assertEquals(listOf("one\nline", "two"), noticeBlocks("one\r\nline\r\n\r\ntwo\r\n"))
    }

    @Test
    fun `notice blocks hold no empty block when text is blank`() {
        assertEquals(emptyList<String>(), noticeBlocks(""))
        assertEquals(emptyList<String>(), noticeBlocks("\n \n\t\n"))
        // Blank lines first hold no block either.
        assertEquals(listOf("one"), noticeBlocks("\n\n  \none"))
    }
}
