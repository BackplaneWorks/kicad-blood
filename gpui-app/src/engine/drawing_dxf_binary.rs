//! Binary DXF group values. Keep string boundaries intact, including embedded
//! newlines, and use the same entity interpreter as the ASCII reader.
use super::R;

const SIGNATURE: &[u8] = b"AutoCAD Binary DXF\r\n\x1a\0";
const SHORT: &str = "Truncated binary DXF record";

fn take<const N: usize>(input: &mut &[u8]) -> R<[u8; N]> {
    let (head, tail) = input.split_first_chunk::<N>().ok_or(SHORT)?;
    *input = tail;
    Ok(*head)
}

pub(super) fn decode(bytes: &[u8]) -> R<Vec<(i32, String)>> {
    let mut input = bytes
        .strip_prefix(SIGNATURE)
        .ok_or("Invalid binary DXF signature")?;
    // Every file starts with group zero, followed by a nonempty keyword.
    // R12 and earlier use a single byte, escaping extended codes with 255.
    if input.first() != Some(&0) {
        return Err("Expected a binary DXF section".into());
    }
    let legacy = input.get(1) != Some(&0);
    let mut pairs = Vec::new();
    while !input.is_empty() {
        let code = if legacy {
            match take::<1>(&mut input)?[0] {
                255 => u16::from_le_bytes(take(&mut input)?),
                c => u16::from(c),
            }
        } else {
            u16::from_le_bytes(take(&mut input)?)
        };
        let value = match code {
            10..=59 | 110..=149 | 210..=239 | 460..=469 | 1010..=1059 => {
                let n = f64::from_le_bytes(take(&mut input)?);
                if !n.is_finite() {
                    return Err(format!("Non-finite binary DXF value in group {code}"));
                }
                n.to_string()
            }
            60..=79 | 170..=179 | 270..=289 | 370..=389 | 400..=409 | 1060..=1070 => {
                i16::from_le_bytes(take(&mut input)?).to_string()
            }
            90..=99 | 420..=429 | 440..=459 | 1071 => {
                i32::from_le_bytes(take(&mut input)?).to_string()
            }
            160..=169 => i64::from_le_bytes(take(&mut input)?).to_string(),
            290..=299 => take::<1>(&mut input)?[0].to_string(),
            310..=319 | 1004 => {
                // Opaque binary data in thumbnails and extended entity data.
                let n = take::<1>(&mut input)?[0] as usize;
                input = input.get(n..).ok_or(SHORT)?;
                continue;
            }
            0..=1071 => {
                let len = input.iter().position(|b| *b == 0).ok_or(SHORT)?;
                let raw = &input[..len];
                input = &input[len + 1..];
                let text = String::from_utf8(raw.to_vec())
                    .unwrap_or_else(|_| raw.iter().copied().map(char::from).collect());
                if matches!(code, 1 | 3) {
                    text
                } else {
                    text.trim().to_owned()
                }
            }
            _ => return Err(format!("Unknown binary DXF group {code}")),
        };
        if code == 0 && value == "EOF" {
            return Ok(pairs);
        }
        pairs.push((i32::from(code), value));
    }
    Err("Missing end of binary DXF".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::drawing_import::{Bit, Shape};
    #[test]
    fn both_code_widths_and_extended_data() {
        for legacy in [false, true] {
            let mut data = SIGNATURE.to_vec();
            let mut push = |code: u16, bytes: &[u8]| {
                if legacy && code < 255 {
                    data.push(code as u8)
                } else {
                    if legacy {
                        data.push(255)
                    }
                    data.extend(code.to_le_bytes());
                }
                data.extend(bytes);
            };
            push(0, b"SECTION\0");
            push(2, b"ENTITIES\0");
            push(0, b"LINE\0");
            push(8, "Ω\0".as_bytes());
            push(10, &1.5f64.to_le_bytes());
            push(20, &2f64.to_le_bytes());
            push(11, &3f64.to_le_bytes());
            push(21, &4f64.to_le_bytes());
            push(1004, &[3, 0, 1, 0]);
            push(1071, &(-17i32).to_le_bytes());
            push(0, b"ENDSEC\0");
            push(0, b"EOF\0");
            let drawing = super::super::read(&data, 1.).unwrap();
            assert_eq!(drawing.pieces[0].layer, "Ω");
            assert_eq!(
                drawing.pieces[0].shape,
                Shape::Bit(Bit::Line([1.5, -2.], [3., -4.]))
            );
            for cut in 0..data.len() {
                assert!(decode(&data[..cut]).is_err())
            }
        }
    }

    #[test]
    #[ignore = "KB_DXF_PAIRS contains paths without -asc.dxf and -bin.dxf"]
    fn binary_equals_ascii() {
        for stem in std::env::split_paths(&std::env::var_os("KB_DXF_PAIRS").unwrap()) {
            let read = |kind| {
                super::super::read(
                    &std::fs::read(format!("{}-{kind}.dxf", stem.display())).unwrap(),
                    1.,
                )
                .unwrap()
            };
            let a = read("asc");
            let b = read("bin");
            assert!(!a.pieces.is_empty());
            assert_eq!(a.sized, b.sized);
            assert_eq!(a.left_out, b.left_out);
            assert_eq!(a.pieces.len(), b.pieces.len());
            for (i, (x, y)) in a.pieces.iter().zip(&b.pieces).enumerate() {
                assert_eq!(x, y, "piece {i}")
            }
            println!("{}: {} pieces match", stem.display(), a.pieces.len());
        }
    }
}
