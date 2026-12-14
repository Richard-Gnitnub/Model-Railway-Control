"""Audio limits and format checks shared by the TV bundle and the exporters."""

MAX_RADIO_CLIP_BYTES = 4 * 1024 * 1024


def starts_with_mp3_frame(data):
    offset = 0
    if data[:3] == b"ID3":
        if len(data) < 10 or not all(byte < 128 for byte in data[6:10]):
            return False
        offset = 10
        for index, byte in enumerate(data[6:10]):
            offset += byte << (7 * (3 - index))
        if data[3] == 4 and data[5] & 0x10:
            offset += 10
    header = data[offset:offset + 4]
    return (
        len(data) - offset >= 24  # Smallest possible Layer III frame.
        and header[0] == 0xFF
        and header[1] & 0xE0 == 0xE0
        and header[1] & 0x18 != 0x08
        and header[1] & 0x06 == 0x02
        and 0 < header[2] >> 4 < 15
        and header[2] & 0x0C != 0x0C
    )
