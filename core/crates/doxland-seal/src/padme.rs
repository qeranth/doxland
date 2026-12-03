pub const fn padme(len: usize) -> usize {
    if len < 2 {
        return len;
    }
    let exponent = usize::BITS - 1 - len.leading_zeros();
    let significant = u32::BITS - exponent.leading_zeros();
    let low = exponent - significant;
    let mask = (1usize << low) - 1;
    (len + mask) & !mask
}

#[cfg(test)]
mod tests {
    use super::padme;

    fn floor_log2(mut value: usize) -> usize {
        let mut log = 0;
        while value > 1 {
            value >>= 1;
            log += 1;
        }
        log
    }

    fn reference(len: usize) -> usize {
        let e = floor_log2(len);
        let s = floor_log2(e) + 1;
        let mask = (1usize << (e - s)) - 1;
        (len + mask) & !mask
    }

    #[test]
    fn matches_the_published_definition() {
        for len in (2..70_000).chain([1 << 20, (1 << 21) + 4, 2_113_540]) {
            assert_eq!(padme(len), reference(len), "{len}");
        }
    }

    #[test]
    fn known_values() {
        assert_eq!(padme(64), 64);
        assert_eq!(padme(65), 72);
        assert_eq!(padme(72), 72);
        assert_eq!(padme(73), 80);
        assert_eq!(padme(1000), 1024);
        assert_eq!(padme(4096), 4096);
        assert_eq!(padme(4097), 4352);
    }
}
