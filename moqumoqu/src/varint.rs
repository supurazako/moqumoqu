//! MOQT draft-22 variable-length integers.
//!
//! The length is given by the number of leading one bits in the first byte:
//! 0 ones = 1 byte (7 value bits), 1 one = 2 bytes (14 bits), and so on up to
//! 7 ones = 8 bytes. `0xFF` marks the 9-byte form holding a full 64-bit value.

/// Appends `value` using the shortest possible encoding.
pub fn put(out: &mut Vec<u8>, value: u64) {
    let len = encoded_len(value);
    if len == 9 {
        out.push(0xFF);
        out.extend_from_slice(&value.to_be_bytes());
        return;
    }

    let mut bytes = [0u8; 8];
    for i in 0..len {
        bytes[len - 1 - i] = (value >> (8 * i)) as u8;
    }
    let ones = len - 1;
    if ones > 0 {
        bytes[0] |= (((1u16 << ones) - 1) << (8 - ones)) as u8;
    }
    out.extend_from_slice(&bytes[..len]);
}

/// Reads one varint, returning the value and the number of bytes consumed.
pub fn get(input: &[u8]) -> Result<(u64, usize), super::NeedMore> {
    let first = *input.first().ok_or(super::NeedMore)?;
    if first == 0xFF {
        if input.len() < 9 {
            return Err(super::NeedMore);
        }
        let mut bytes = [0u8; 8];
        bytes.copy_from_slice(&input[1..9]);
        return Ok((u64::from_be_bytes(bytes), 9));
    }

    let len = first.leading_ones() as usize + 1;
    if input.len() < len {
        return Err(super::NeedMore);
    }

    let data_bits = 8 - len;
    let mut value = u64::from(first) & ((1u64 << data_bits) - 1);
    for byte in &input[1..len] {
        value = (value << 8) | u64::from(*byte);
    }
    Ok((value, len))
}

/// Number of bytes the shortest encoding of `value` takes.
pub fn encoded_len(value: u64) -> usize {
    let mut len = 1;
    while len < 9 && value >= (1u64 << (7 * len)) {
        len += 1;
    }
    len
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let values = [
            0,
            1,
            127,
            128,
            16_383,
            16_384,
            (1 << 21) - 1,
            1 << 21,
            (1 << 56) - 1,
            1 << 56,
            u64::MAX,
        ];
        for value in values {
            let mut buf = Vec::new();
            put(&mut buf, value);
            assert_eq!(buf.len(), encoded_len(value), "value {value}");
            assert_eq!(get(&buf), Ok((value, buf.len())), "value {value}");
        }
    }

    #[test]
    fn known_vectors() {
        assert_eq!(
            {
                let mut b = Vec::new();
                put(&mut b, 64);
                b
            },
            [0x40]
        );
        assert_eq!(
            {
                let mut b = Vec::new();
                put(&mut b, 128);
                b
            },
            [0x80, 0x80]
        );
        assert_eq!(
            {
                let mut b = Vec::new();
                put(&mut b, 0x2F00);
                b
            },
            [0xAF, 0x00]
        );
        assert_eq!(get(&[0x80, 0x80]), Ok((128, 2)));
        assert_eq!(get(&[0xAF, 0x00]), Ok((0x2F00, 2)));
    }

    #[test]
    fn length_boundaries() {
        for len in 1..=8usize {
            let min = if len == 1 { 0 } else { 1u64 << (7 * (len - 1)) };
            let max = (1u64 << (7 * len)) - 1;
            for value in [min, max] {
                let mut buf = Vec::new();
                put(&mut buf, value);
                assert_eq!(buf.len(), len, "value {value}");
                assert_eq!(
                    buf[0].leading_ones() as usize,
                    len - 1,
                    "value {value}: prefix"
                );
                assert_eq!(get(&buf), Ok((value, len)), "value {value}");
            }
        }
    }

    #[test]
    fn nine_byte_form() {
        for value in [1u64 << 56, (1u64 << 63) + 12345, u64::MAX] {
            let mut buf = Vec::new();
            put(&mut buf, value);
            assert_eq!(buf.len(), 9);
            assert_eq!(buf[0], 0xFF);
            assert_eq!(get(&buf), Ok((value, 9)));
        }
    }

    #[test]
    fn truncated_encodings_need_more() {
        for len in 1..=8usize {
            let mut buf = Vec::new();
            put(&mut buf, (1u64 << (7 * (len - 1))).max(1));
            let truncated = &buf[..buf.len() - 1];
            assert_eq!(get(truncated), Err(crate::NeedMore), "len {len}");
        }
        let mut buf = Vec::new();
        put(&mut buf, u64::MAX);
        assert_eq!(get(&buf[..8]), Err(crate::NeedMore));
    }

    #[test]
    fn needs_more() {
        assert_eq!(get(&[]), Err(crate::NeedMore));
        assert_eq!(get(&[0x80]), Err(crate::NeedMore));
        assert_eq!(get(&[0x40]), Ok((0x40, 1)));
        assert_eq!(get(&[0xFF, 0, 0, 0, 0, 0, 0, 0, 0]), Ok((0, 9)));
    }
}
