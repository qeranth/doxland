use crate::frame::{MediaResult, Status};
use crate::limits::MEDIA_MAX_ASCII_ROWS;
use crate::pixels::Image;
use crate::resample::resize;
use crate::response::AsciiArt;

pub const RAMP: &[u8] = b" .:-=+*#%@";

pub fn rows_for(width: u32, height: u32, cols: u16) -> u16 {
    let numerator = u64::from(cols) * u64::from(height);
    let rows = (numerator + u64::from(width)) / (2 * u64::from(width.max(1)));
    u16::try_from(rows.clamp(1, u64::from(MEDIA_MAX_ASCII_ROWS))).unwrap_or(MEDIA_MAX_ASCII_ROWS)
}

pub fn render(straight: &Image, cols: u16) -> MediaResult<AsciiArt> {
    let rows = rows_for(straight.width, straight.height, cols);
    let luma = straight.composited_luma()?;
    let small = resize(&luma, u32::from(cols), u32::from(rows))?;
    drop(luma);
    let steps = u32::try_from(RAMP.len() - 1).map_err(|_| Status::Options)?;
    let mut text = String::new();
    text.try_reserve_exact(usize::from(rows) * (usize::from(cols) + 1))
        .map_err(|_| Status::Memory)?;
    for (at, line) in small.data.chunks_exact(usize::from(cols)).enumerate() {
        if at > 0 {
            text.push('\n');
        }
        for value in line {
            let step = (u32::from(*value) * steps + 127) / 255;
            text.push(char::from(RAMP[usize::try_from(step).unwrap_or(0)]));
        }
    }
    Ok(AsciiArt { cols, rows, text })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_follow_the_aspect_of_character_cells() {
        assert_eq!(rows_for(800, 600, 80), 30);
        assert_eq!(rows_for(100, 100, 40), 20);
        assert_eq!(rows_for(10_000, 1, 160), 1);
        assert_eq!(rows_for(1, 16_384, 160), MEDIA_MAX_ASCII_ROWS);
    }

    #[test]
    fn bright_pixels_draw_dense_characters() {
        let mut data = vec![0u8; 80 * 40];
        for value in &mut data[40 * 40..] {
            *value = 255;
        }
        let image = Image::from_data(80, 40, 1, data).unwrap();
        let art = render(&image, 40).unwrap();
        assert_eq!((art.cols, art.rows), (40, 10));
        let lines: Vec<&str> = art.text.split('\n').collect();
        assert_eq!(lines.len(), 10);
        assert!(lines.iter().all(|line| line.len() == 40));
        assert!(lines[0].chars().all(|c| c == ' '));
        assert!(lines[9].chars().all(|c| c == '@'));
    }
}
