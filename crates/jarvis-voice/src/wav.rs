use crate::VoiceError;

pub const RATE: u32 = 16_000;
pub const LIMIT: usize = 10 * 1024 * 1024;

pub fn encode(samples: &[i16]) -> Vec<u8> {
    // Recorder bounds samples to one minute.
    let len = std::mem::size_of_val(samples) as u32;
    let mut wav = Vec::with_capacity(44 + len as usize);
    wav.extend(b"RIFF");
    wav.extend((36 + len).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(RATE.to_le_bytes());
    wav.extend((RATE * 2).to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(len.to_le_bytes());
    for sample in samples {
        wav.extend(sample.to_le_bytes());
    }
    wav
}

#[cfg(any(windows, test))]
pub fn compute_rms_level(samples: &[i16]) -> u8 {
    if samples.is_empty() {
        return 0;
    }
    let power = samples.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() / samples.len() as f64;
    (power.sqrt() * 100.0 / 32768.0).round() as u8
}

pub fn duration_ms(wav: &[u8]) -> Result<u64, VoiceError> {
    let invalid = || VoiceError::Invalid("请提供有效且含音频数据的 RIFF WAV 文件".into());
    if wav.len() > LIMIT {
        return Err(VoiceError::Invalid("WAV 不能超过 10 MiB".into()));
    }
    if wav.len() < 12 || &wav[..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return Err(invalid());
    }
    let number = |b: &[u8]| u32::from_le_bytes(b[..4].try_into().unwrap()) as usize;
    let end = number(&wav[4..]).checked_add(8).ok_or_else(invalid)?;
    let mut rest = wav.get(12..end).ok_or_else(invalid)?;
    let mut rate = 0;
    while rest.len() >= 8 {
        let len = number(&rest[4..]);
        let chunk = rest[8..].get(..len).ok_or_else(invalid)?;
        match &rest[..4] {
            b"fmt " if len >= 16 => rate = number(&chunk[8..]),
            b"data" if rate > 0 && len > 0 => return Ok(len as u64 * 1000 / rate as u64),
            _ => {}
        }
        rest = rest.get(8 + len + len % 2..).ok_or_else(invalid)?;
    }
    Err(invalid())
}

#[test]
fn wave_pcm() {
    let w = encode(&[0, -1, i16::MIN]);
    assert_eq!(w.len(), 50);
    assert_eq!(&w[..12], b"RIFF*\0\0\0WAVE");
    assert_eq!(&w[12..24], b"fmt \x10\0\0\0\x01\0\x01\0");
    assert_eq!(&w[24..28], &16000u32.to_le_bytes());
    assert_eq!(&w[28..32], &32000u32.to_le_bytes());
    assert_eq!(&w[32..], b"\x02\0\x10\0data\x06\0\0\0\0\0\xff\xff\0\x80");
    assert_eq!(duration_ms(&encode(&[1; 1600])).unwrap(), 100);
    for invalid in [&w[..10], &w[..49], &encode(&[]), &vec![0; LIMIT + 1]] {
        assert!(duration_ms(invalid).is_err());
    }
    assert_eq!(compute_rms_level(&[]), 0);
    assert_eq!(compute_rms_level(&[0; 10]), 0);
    assert_eq!(compute_rms_level(&[16384, -16384]), 50);
    assert_eq!(compute_rms_level(&[i16::MIN]), 100);
}
