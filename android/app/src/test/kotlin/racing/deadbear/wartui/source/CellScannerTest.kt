package racing.deadbear.wartui.source

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.params.ParameterizedTest
import org.junit.jupiter.params.provider.Arguments
import org.junit.jupiter.params.provider.EnumSource
import org.junit.jupiter.params.provider.MethodSource
import racing.deadbear.wartui.core.CellTech

/** The mapping from Android's values to a cell. Every identity is the test network's, and invented. */
class CellScannerTest {
    @ParameterizedTest
    @EnumSource(CellTech::class)
    fun `platform cell keeps every value when android gives them all`(tech: CellTech) {
        val cell = cell(tech = tech)

        assertEquals(
            PlatformCell(tech, true, "001", "01", 1234L, 56789L, 1850, "Test Network", -97, 5_000L),
            cell,
        )
        assertTrue(cell.fullyIdentified)
    }

    @Test
    fun `platform cell passes unavailable values on when android gives a neighbor by its signal alone`() {
        val cell =
            cell(
                registered = false,
                mcc = null,
                mnc = null,
                area = Int.MAX_VALUE,
                cellId = Int.MAX_VALUE.toLong(),
                channel = Int.MAX_VALUE,
                operator = null,
                dbm = Int.MAX_VALUE,
            )

        assertEquals("", cell.mcc)
        assertEquals("", cell.mnc)
        assertEquals(Int.MAX_VALUE.toLong(), cell.area)
        assertEquals(Int.MAX_VALUE.toLong(), cell.cellId)
        assertNull(cell.channel)
        assertNull(cell.operator)
        assertEquals(Int.MAX_VALUE, cell.dbm)
        assertFalse(cell.fullyIdentified)
    }

    @Test
    fun `platform cell keeps nr cell id whole when it is wider than an int`() {
        val cell = cell(tech = CellTech.NR, cellId = WIDE_NCI)

        val result = cell.toResult(wallNowMs = 100_000L, elapsedNowMs = 6_200L)

        assertEquals(WIDE_NCI, result.cellId)
        assertEquals(98_800L, result.heardAtMs)
        assertTrue(cell.fullyIdentified)
    }

    @Test
    fun `platform cell keeps leading zeros when network codes have them`() {
        val result = cell(mcc = "001", mnc = "001").toResult(wallNowMs = 0L, elapsedNowMs = 0L)

        assertEquals("001", result.mcc)
        assertEquals("001", result.mnc)
    }

    @ParameterizedTest
    @MethodSource("partial")
    fun `platform cell is not fully identified when one part is missing`(cell: PlatformCell) = assertFalse(cell.fullyIdentified)

    @Test
    fun `platform cell and answer name no identity when printed`() {
        val cell = cell()

        assertEquals("PlatformCell(tech=LTE, registered=true, dbm=-97, timestampMs=5000)", cell.toString())
        assertEquals("Heard(cells=[$cell])", CellAnswer.Heard(listOf(cell)).toString())
    }

    private companion object {
        /** A 36-bit cell ID, the widest NR has. */
        const val WIDE_NCI = 68_719_476_000L

        fun cell(
            tech: CellTech = CellTech.LTE,
            registered: Boolean = true,
            mcc: String? = "001",
            mnc: String? = "01",
            area: Int = 1234,
            cellId: Long = 56789L,
            channel: Int = 1850,
            operator: CharSequence? = "Test Network",
            dbm: Int = -97,
        ) = platformCell(tech, registered, mcc, mnc, area, cellId, channel, operator, dbm, timestampMs = 5_000L)

        @JvmStatic
        fun partial(): List<Arguments> =
            listOf(
                cell(mcc = null),
                cell(mnc = null),
                cell(area = Int.MAX_VALUE),
                cell(area = 0),
                cell(cellId = Int.MAX_VALUE.toLong()),
                cell(cellId = 0L),
                cell(tech = CellTech.NR, cellId = Long.MAX_VALUE),
            ).map { Arguments.of(it) }
    }
}
