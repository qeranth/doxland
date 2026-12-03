const EXIF_PREFIX: &[u8] = b"Exif\0\0";
const ORIENTATION_TAG: u16 = 0x0112;
const SHORT: u16 = 3;
const IFD_ENTRY_LEN: usize = 12;
const IFD_ENTRIES_MAX: usize = 1024;

pub fn orientation(payload: &[u8]) -> u8 {
    let tiff = payload.strip_prefix(EXIF_PREFIX).unwrap_or(payload);
    read(tiff).unwrap_or(1)
}

fn read(tiff: &[u8]) -> Option<u8> {
    let big = match tiff.get(..4)? {
        b"II*\0" => false,
        b"MM\0*" => true,
        _ => return None,
    };
    let u16_at = |at: usize| -> Option<u16> {
        let bytes: [u8; 2] = tiff.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if big {
            u16::from_be_bytes(bytes)
        } else {
            u16::from_le_bytes(bytes)
        })
    };
    let u32_at = |at: usize| -> Option<u32> {
        let bytes: [u8; 4] = tiff.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if big {
            u32::from_be_bytes(bytes)
        } else {
            u32::from_le_bytes(bytes)
        })
    };
    let ifd = usize::try_from(u32_at(4)?).ok()?;
    let count = usize::from(u16_at(ifd)?);
    if count > IFD_ENTRIES_MAX {
        return None;
    }
    for index in 0..count {
        let entry = ifd
            .checked_add(2)?
            .checked_add(index.checked_mul(IFD_ENTRY_LEN)?)?;
        if u16_at(entry)? != ORIENTATION_TAG {
            continue;
        }
        if u16_at(entry.checked_add(2)?)? != SHORT || u32_at(entry.checked_add(4)?)? != 1 {
            return None;
        }
        let value = u16_at(entry.checked_add(8)?)?;
        return u8::try_from(value).ok().filter(|v| (1..=8).contains(v));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiff(big: bool, entries: &[(u16, u16, u32, u16)]) -> Vec<u8> {
        let u16b = |v: u16| {
            if big {
                v.to_be_bytes()
            } else {
                v.to_le_bytes()
            }
        };
        let u32b = |v: u32| {
            if big {
                v.to_be_bytes()
            } else {
                v.to_le_bytes()
            }
        };
        let mut out = Vec::new();
        out.extend_from_slice(if big { b"MM\0*" } else { b"II*\0" });
        out.extend_from_slice(&u32b(8));
        out.extend_from_slice(&u16b(u16::try_from(entries.len()).unwrap()));
        for &(tag, kind, count, value) in entries {
            out.extend_from_slice(&u16b(tag));
            out.extend_from_slice(&u16b(kind));
            out.extend_from_slice(&u32b(count));
            out.extend_from_slice(&u16b(value));
            out.extend_from_slice(&[0, 0]);
        }
        out.extend_from_slice(&u32b(0));
        out
    }

    #[test]
    fn reads_only_the_orientation_of_ifd0() {
        for big in [false, true] {
            for value in 1..=8 {
                let body = tiff(
                    big,
                    &[(0x010F, 2, 4, 0), (ORIENTATION_TAG, SHORT, 1, value)],
                );
                assert_eq!(orientation(&body), u8::try_from(value).unwrap());
                let mut prefixed = EXIF_PREFIX.to_vec();
                prefixed.extend_from_slice(&body);
                assert_eq!(orientation(&prefixed), u8::try_from(value).unwrap());
            }
        }
    }

    #[test]
    fn anything_malformed_reads_as_one() {
        assert_eq!(orientation(b""), 1);
        assert_eq!(orientation(b"II*\0\xff\xff\xff\xff"), 1);
        assert_eq!(
            orientation(&tiff(false, &[(ORIENTATION_TAG, SHORT, 1, 9)])),
            1
        );
        assert_eq!(
            orientation(&tiff(false, &[(ORIENTATION_TAG, SHORT, 1, 0)])),
            1
        );
        assert_eq!(orientation(&tiff(false, &[(ORIENTATION_TAG, 4, 1, 6)])), 1);
        assert_eq!(
            orientation(&tiff(false, &[(ORIENTATION_TAG, SHORT, 2, 6)])),
            1
        );
        let mut truncated = tiff(true, &[(ORIENTATION_TAG, SHORT, 1, 6)]);
        truncated.truncate(18);
        assert_eq!(orientation(&truncated), 1);
        let mut huge = tiff(false, &[]);
        huge[8] = 0xff;
        huge[9] = 0xff;
        assert_eq!(orientation(&huge), 1);
        let mut far = tiff(false, &[]);
        far[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(orientation(&far), 1);
    }
}
