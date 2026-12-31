//! The network protocol of OpenRGB, as far as setting colours needs it. It is
//! the first version of the protocol, which every OpenRGB still understands.
//! From the documentation of its SDK.

use crate::color::Color;

pub const PORT: u16 = 6742;
pub const HEADER: usize = 16;
/// Asks how many devices there are.
pub const COUNT: u32 = 0;
/// Asks everything about one device.
pub const DEVICE: u32 = 1;
/// Tells who is asking. The user sees this name in OpenRGB.
pub const NAME: u32 = 50;
/// Lets a device show the colours it is sent.
pub const TAKE_COLORS: u32 = 1100;
const COLORS: u32 = 1050;
const MAGIC: &[u8; 4] = b"ORGB";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub device: u32,
    pub packet: u32,
    pub size: u32,
}

impl Header {
    pub fn read(bytes: &[u8; HEADER]) -> Option<Self> {
        let number = |at: usize| {
            let bytes = [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]];
            u32::from_le_bytes(bytes)
        };
        bytes.starts_with(MAGIC).then(|| Self {
            device: number(4),
            packet: number(8),
            size: number(12),
        })
    }
}

pub fn packet(device: u32, packet: u32, data: &[u8]) -> Vec<u8> {
    let mut bytes = MAGIC.to_vec();
    for number in [device, packet, data.len() as u32] {
        bytes.extend(number.to_le_bytes());
    }
    bytes.extend(data);
    bytes
}

/// Gives all lights of a device one colour.
pub fn paint(device: u32, lights: u16, color: Color) -> Vec<u8> {
    let size = 4 + 2 + 4 * u32::from(lights);
    let mut data = size.to_le_bytes().to_vec();
    data.extend(lights.to_le_bytes());
    for _ in 0..lights {
        data.extend([color.r, color.g, color.b, 0]);
    }
    packet(device, COLORS, &data)
}

/// Goes through the description of a device.
struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn skip(&mut self, count: usize) -> Option<()> {
        self.0 = self.0.get(count..)?;
        Some(())
    }

    fn short(&mut self) -> Option<usize> {
        let (number, rest) = self.0.split_first_chunk::<2>()?;
        self.0 = rest;
        Some(u16::from_le_bytes(*number).into())
    }

    /// Text or a list, with its length in front.
    fn skip_long(&mut self, size: usize) -> Option<()> {
        let count = self.short()?;
        self.skip(count * size)
    }
}

/// How many lights a device has, from everything about it.
pub fn lights(device: &[u8]) -> Option<u16> {
    let mut reader = Reader(device);
    reader.skip(4 + 4)?; // The size of all this, and the type.
    for _ in 0..5 {
        // Name, description, version, serial number and location.
        reader.skip_long(1)?;
    }
    let modes = reader.short()?;
    reader.skip(4)?; // Which mode is active.
    for _ in 0..modes {
        reader.skip_long(1)?;
        // Value, flags, speeds, numbers of colours, speed, direction and kind.
        reader.skip(9 * 4)?;
        reader.skip_long(4)?;
    }
    let zones = reader.short()?;
    for _ in 0..zones {
        reader.skip_long(1)?;
        reader.skip(4 * 4)?; // Type, and the least, the most and all lights.
        reader.skip_long(1)?;
    }
    let lights = reader.short()?;
    for _ in 0..lights {
        reader.skip_long(1)?;
        reader.skip(4)?;
    }
    // One colour for each of them.
    reader.short()?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> Vec<u8> {
        let mut bytes = (text.len() as u16 + 1).to_le_bytes().to_vec();
        bytes.extend(text.bytes());
        bytes.push(0);
        bytes
    }

    /// A keyboard with a matrix of keys and a strip, built as documented.
    fn keyboard() -> Vec<u8> {
        let mut data = 5u32.to_le_bytes().to_vec();
        for words in ["Keyboard", "A keyboard", "1.0", "", "HID: 1"] {
            data.extend(text(words));
        }
        data.extend(2u16.to_le_bytes());
        data.extend(0u32.to_le_bytes());
        for (mode, colors) in [("Direct", 0u16), ("Static", 1)] {
            data.extend(text(mode));
            data.extend([0; 9 * 4]);
            data.extend(colors.to_le_bytes());
            data.extend(vec![9; usize::from(colors) * 4]);
        }
        data.extend(2u16.to_le_bytes());
        for (zone, matrix) in [("Keys", 8 + 4 * 4u16), ("Strip", 0)] {
            data.extend(text(zone));
            data.extend([0; 4 * 4]);
            data.extend(matrix.to_le_bytes());
            data.extend(vec![1; matrix.into()]);
        }
        data.extend(3u16.to_le_bytes());
        for key in ["Key: A", "Key: B", "Strip"] {
            data.extend(text(key));
            data.extend([0; 4]);
        }
        data.extend(3u16.to_le_bytes());
        data.extend([0; 3 * 4]);
        let mut all = (data.len() as u32 + 4).to_le_bytes().to_vec();
        all.extend(data);
        all
    }

    #[test]
    fn counts_the_lights_of_a_device() {
        let keyboard = keyboard();
        assert_eq!(lights(&keyboard), Some(3));
        // Cut off anywhere, it must not fail in any other way.
        for length in 0..keyboard.len() - 3 * 4 {
            assert_eq!(lights(&keyboard[..length]), None, "{length}");
        }
    }

    #[test]
    fn packets_have_a_header() {
        let packet = paint(7, 2, Color::rgb(1, 2, 3));
        let header = Header::read(packet.first_chunk().unwrap()).unwrap();
        assert_eq!((header.device, header.packet, header.size), (7, 1050, 14));
        assert_eq!(packet.len(), HEADER + 14);
        assert_eq!(
            packet[HEADER..],
            [14, 0, 0, 0, 2, 0, 1, 2, 3, 0, 1, 2, 3, 0]
        );
        assert_eq!(Header::read(&[0; HEADER]), None);
    }
}
