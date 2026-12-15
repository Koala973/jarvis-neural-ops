use crate::VoiceError;

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let mut b = [0; 4];
        b[1..=chunk.len()].copy_from_slice(chunk);
        let word = u32::from_be_bytes(b);
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            out.push(if i > chunk.len() {
                '='
            } else {
                ALPHABET[((word >> shift) & 63) as usize] as char
            });
        }
    }
    out
}

pub fn decode(text: &str, limit: usize) -> Result<Vec<u8>, VoiceError> {
    let invalid = || VoiceError::Invalid("Base64 音频格式错误".into());
    let mut out = Vec::new();
    let mut group = [0u8; 4];
    let mut n = 0;
    let mut padded = false;
    for b in text.bytes().filter(|b| !b.is_ascii_whitespace()) {
        if padded {
            return Err(invalid());
        }
        group[n] = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => 64,
            _ => return Err(invalid()),
        };
        n += 1;
        if n == 4 {
            let [a, b, c, d] = group;
            if a == 64 || b == 64 {
                return Err(invalid());
            }
            let len = match (c, d) {
                (64, 64) if b & 15 == 0 => 1,
                (64, _) => return Err(invalid()),
                (_, 64) if c & 3 == 0 => 2,
                (_, 64) => return Err(invalid()),
                _ => 3,
            };
            if out.len() + len > limit {
                return Err(VoiceError::Invalid("音频超出大小限制".into()));
            }
            out.extend_from_slice(&[a << 2 | b >> 4, b << 4 | c >> 2, c << 6 | d][..len]);
            padded = len < 3;
            n = 0;
        }
    }
    if n != 0 {
        return Err(invalid());
    }
    Ok(out)
}

#[test]
fn base64_vectors() {
    for (bytes, s) in [
        (b"".as_slice(), ""),
        (b"f", "Zg=="),
        (b"fo", "Zm8="),
        (b"foo", "Zm9v"),
        (&[251, 255, 255], "+///"),
    ] {
        assert_eq!(encode(bytes), s);
        assert_eq!(decode(s, 3).unwrap(), bytes);
    }
    assert_eq!(decode("Zm\r\n9v", 3).unwrap(), b"foo");
    for bad in [
        "=AAA", "AA=A", "!!!!", "a", "AAA", "AB==", "AAB=", "AA==AA==", "AAAA=",
    ] {
        assert!(decode(bad, 10).is_err());
    }
    assert!(decode("Zm9v", 2).is_err());
}
