//! Writes pictures as PNG files. They aren't compressed: they only travel
//! within this PC or the home network.

/// From red, green, blue and alpha for each pixel, multiplied by alpha.
pub fn write(width: u32, height: u32, premultiplied: &[u8]) -> Vec<u8> {
    let mut rows = Vec::with_capacity(premultiplied.len() + height as usize);
    for row in premultiplied.chunks_exact(width.max(1) as usize * 4) {
        rows.push(0); // No filter.
        for &[r, g, b, a] in row.as_chunks::<4>().0 {
            let straight = |channel: u8| match u32::from(a) {
                0 => 0,
                a => (u32::from(channel) * 255 / a).min(255) as u8,
            };
            rows.extend([straight(r), straight(g), straight(b), a]);
        }
    }
    let mut data = vec![0x78, 0x01];
    let mut blocks = rows.chunks(0xFFFF).peekable();
    while let Some(block) = blocks.next() {
        let length = block.len() as u16;
        data.push(u8::from(blocks.peek().is_none()));
        data.extend(length.to_le_bytes());
        data.extend((!length).to_le_bytes());
        data.extend(block);
    }
    data.extend(adler(&rows).to_be_bytes());

    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut about = [width.to_be_bytes(), height.to_be_bytes()].concat();
    // Eight bits for each of four channels, and nothing unusual.
    about.extend([8, 6, 0, 0, 0]);
    chunk(&mut png, b"IHDR", &about);
    chunk(&mut png, b"IDAT", &data);
    chunk(&mut png, b"IEND", &[]);
    png
}

fn chunk(png: &mut Vec<u8>, name: &[u8; 4], data: &[u8]) {
    png.extend((data.len() as u32).to_be_bytes());
    let start = png.len();
    png.extend(name);
    png.extend(data);
    let checksum = crc(&png[start..]);
    png.extend(checksum.to_be_bytes());
}

fn crc(data: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn adler(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    // As many as can't overflow.
    for part in data.chunks(5552) {
        for byte in part {
            a += u32::from(*byte);
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksums_match_their_definitions() {
        assert_eq!(crc(b"123456789"), 0xCBF4_3926);
        assert_eq!(adler(b"Wikipedia"), 0x11E6_0398);
    }

    #[test]
    fn has_every_part() {
        // A pixel of half-transparent red, and one that can't be seen.
        let png = write(2, 1, &[128, 0, 0, 128, 0, 0, 0, 0]);
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x02\0\0\0\x01"));
        let data = png.windows(4).position(|name| name == b"IDAT").unwrap() + 4;
        let expected = [
            0x78, 0x01, 1, 9, 0, 0xF6, 0xFF, 0, 255, 0, 0, 128, 0, 0, 0, 0,
        ];
        assert_eq!(png[data..data + 16], expected);
        assert!(png.ends_with(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82]));
    }

    #[test]
    fn splits_large_pictures() {
        let png = write(300, 100, &vec![255; 300 * 100 * 4]);
        // Two blocks with five bytes in front of each.
        let rows = 100 * (300 * 4 + 1);
        assert_eq!(png.len(), 8 + 25 + 12 + 2 + rows + 2 * 5 + 4 + 12);
    }
}
