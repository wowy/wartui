package racing.deadbear.wartui.source

// What a sighting keeps of an advertisement, read from its raw data by type (Bluetooth Assigned
// Numbers, section 2.3). Android's own text of a name replaces any byte that is not UTF-8, and a name
// is stored as it was sent.

/** The types an advertisement almost always carries one of: a scan filters on their presence. */
internal val ADVERTISED_TYPES =
    listOf(
        // Flags.
        0x01,
        // Service UUIDs: 16-bit, some and all, then 128-bit, some and all.
        0x02,
        0x03,
        0x06,
        0x07,
        SHORT_NAME,
        COMPLETE_NAME,
        // Service data, by 16-bit and 128-bit UUID.
        0x16,
        0x21,
        MANUFACTURER_DATA,
    )

/** The name in [data], the complete one or else the shortened one, or empty when it sent none. */
internal fun advertisedName(data: Map<Int, ByteArray>): ByteArray =
    listOf(COMPLETE_NAME, SHORT_NAME).firstNotNullOfOrNull { type -> data[type]?.takeIf { it.isNotEmpty() } } ?: ByteArray(0)

/** The company identifier [data]'s manufacturer data starts with, little-endian, or null when it sent none. */
internal fun advertisedCompany(data: Map<Int, ByteArray>): UShort? {
    val bytes = data[MANUFACTURER_DATA]?.takeIf { it.size >= 2 } ?: return null
    return (bytes[0].toUByte().toInt() or (bytes[1].toUByte().toInt() shl 8)).toUShort()
}

private const val SHORT_NAME = 0x08
private const val COMPLETE_NAME = 0x09
private const val MANUFACTURER_DATA = 0xFF
