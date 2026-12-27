// KRData envelope wrapper and KSV/KSIMRP replay commands.
use super::{error, Answer};
use openkart_archive::{checksum, xor};
use serde_json::json;

fn word(data: &[u8], offset: usize) -> Result<u32, String> {
    Ok(u32::from_le_bytes(
        data.get(offset..offset + 4)
            .ok_or_else(|| error("offset out of bounds"))?
            .try_into()
            .unwrap(),
    ))
}

fn decode(bytes: &[u8]) -> Result<Vec<u8>, String> {
    openkart_archive::krdata::decode(bytes)
}

/// Wrap already compressed KSV payload bytes in the canonical KRData envelope.
pub fn encode_envelope(data: &[u8], compressed: &[u8]) -> Vec<u8> {
    let mut output = vec![83, 3];
    output.extend(checksum(data, 0).to_le_bytes());
    output.extend(912888630u32.to_le_bytes());
    output.extend((data.len() as i32).to_le_bytes());
    output.extend(xor(compressed, 912888630));
    output
}

pub fn command(
    op: u32,
    a: &[f64],
    compress: impl FnOnce(&[u8]) -> Result<Vec<u8>, &'static str>,
) -> Answer {
    match op {
        4 => {
            let bytes: Vec<u8> = a.iter().map(|v| *v as u8).collect();
            Ok(json!(decode(&bytes)?))
        }
        5 => {
            let data: Vec<u8> = a.iter().map(|v| *v as u8).collect();
            let compressed = compress(&data).map_err(error)?;
            Ok(json!(encode_envelope(&data, &compressed)))
        }
        6 => {
            let mut result = (a.len() as u32).to_le_bytes().to_vec();
            result.extend(a.iter().map(|v| *v as u8));
            Ok(json!(result))
        }
        7 => {
            let bytes: Vec<u8> = a.iter().map(|v| *v as u8).collect();
            if bytes.len() < 4 {
                return Err(error("KSV file is shorter than 4 bytes."));
            }
            let length = word(&bytes, 0)? as usize;
            if length != bytes.len() - 4 {
                return Err(format!(
                    "KSV header length {} does not match file length {}.",
                    length,
                    bytes.len() - 4
                ));
            }
            Ok(json!(decode(&bytes[4..])?))
        }
        8 => {
            let payload: Vec<u8> = a.iter().map(|v| *v as u8).collect();
            if payload.len() + 16 > 64 * 1024 * 1024 {
                return Err(error("enhanced replay cannot exceed 64 MiB."));
            }
            let mut output = b"KSIMRP01".to_vec();
            output.extend((payload.len() as u32).to_le_bytes());
            output.extend(checksum(&payload, 0).to_le_bytes());
            output.extend(payload);
            Ok(json!(output))
        }
        9 => {
            let bytes: Vec<u8> = a.iter().map(|v| *v as u8).collect();
            let invalid = || error("enhanced replay content is invalid or incomplete.");
            if !(16..=64 * 1024 * 1024).contains(&bytes.len()) {
                return Err(invalid());
            }
            if &bytes[..8] != b"KSIMRP01" {
                return Err(error("unsupported enhanced replay version."));
            }
            let payload = &bytes[16..];
            if word(&bytes, 8)? as usize != payload.len()
                || word(&bytes, 12)? != checksum(payload, 0)
            {
                return Err(invalid());
            }
            Ok(json!(payload))
        }
        10 => Ok(json!(
            a.len() >= 6
                && a[..6]
                    .iter()
                    .map(|v| *v as u8)
                    .eq(b"KSIMRP".iter().copied())
        )),
        _ => Err(error("Invalid KRData operation")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Fixed Python zlib.compress(data, 6) streams and independently packed headers
    // using zlib.adler32(data, 0). Neither writer supplies the expected bytes.
    const DATA: &[u8] = &[0, 128, 255];
    const ENVELOPE: &[u8] = &[
        83, 3, 127, 1, 255, 1, 54, 147, 105, 54, 3, 0, 0, 0, 143, 244, 121, 218, 64, 107, 142, 52,
        123, 97, 130,
    ];

    fn args(bytes: &[u8]) -> Vec<f64> {
        bytes.iter().copied().map(f64::from).collect()
    }

    fn run(op: u32, bytes: &[u8]) -> Answer {
        command(op, &args(bytes), |_| panic!("unexpected compression"))
    }

    fn check_writers(data: &[u8], compressed: &[u8], expected: &[u8]) {
        assert!(encode_envelope(data, compressed) == expected);
        let mut calls = 0;
        let result = command(5, &args(data), |input| {
            calls += 1;
            assert!(input == data);
            Ok(compressed.to_vec())
        });
        assert_eq!(calls, 1);
        let envelope: Vec<u8> = serde_json::from_value(result.unwrap()).unwrap();
        assert!(envelope == expected);
        let file: Vec<u8> = serde_json::from_value(run(6, &envelope).unwrap()).unwrap();
        assert!(file[..4] == [expected.len() as u8, 0, 0, 0]);
        assert!(file[4..] == *expected);
        assert!(run(7, &file).unwrap() == json!(data));
    }

    #[test]
    fn empty_envelope_and_ksv_round_trip() {
        check_writers(
            &[],
            &[120, 156, 3, 0, 0, 0, 0, 1],
            &[
                83, 3, 0, 0, 0, 0, 54, 147, 105, 54, 0, 0, 0, 0, 143, 244, 25, 178, 184, 100, 142,
                55,
            ],
        );
    }

    #[test]
    fn binary_envelope_and_ksv_round_trip() {
        check_writers(
            DATA,
            &[120, 156, 99, 104, 248, 15, 0, 2, 2, 1, 128],
            ENVELOPE,
        );
    }

    #[test]
    fn compression_error_returns_no_envelope() {
        let mut calls = 0;
        let result = command(5, &args(DATA), |_| {
            calls += 1;
            Err("compression failed")
        });
        assert_eq!(calls, 1);
        assert_eq!(result.err().as_deref(), Some("compression failed"));
    }

    #[test]
    fn ksv_rejects_bad_length_truncation_and_corruption() {
        let mut file = [&[ENVELOPE.len() as u8, 0, 0, 0][..], ENVELOPE].concat();
        assert!(run(7, &file[..3]).is_err());
        file[0] -= 1;
        assert!(run(7, &file).is_err());
        // Match the outer length so the truncated stream reaches the decoder.
        assert!(run(7, &file[..file.len() - 1]).is_err());
        file[0] += 1;
        file[4 + 14] ^= 1;
        assert!(run(7, &file).is_err());
        file[4 + 14] ^= 1;
        file[4 + 2] ^= 1;
        assert_eq!(
            run(7, &file).err().as_deref(),
            Some("KSV KRData checksum mismatch.")
        );
    }

    #[test]
    fn enhanced_replay_has_its_own_container() {
        let enhanced = b"KSIMRP01\x03\0\0\0\x7f\x01\xff\x01\0\x80\xff";
        assert!(run(8, DATA).unwrap() == json!(enhanced));
        assert!(run(9, enhanced).unwrap() == json!(DATA));
        assert_eq!(run(10, enhanced).unwrap(), true);
        assert_eq!(run(10, ENVELOPE).unwrap(), false);
        assert_eq!(
            run(9, ENVELOPE).err().as_deref(),
            Some("unsupported enhanced replay version.")
        );
    }
}
