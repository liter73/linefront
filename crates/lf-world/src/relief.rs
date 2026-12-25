//! Рельеф: средняя высота каждой клетки из картинки PNG.
//!
//! Картинка серая, 16 бит на точку, одна точка на клетку, север сверху. Значение равно высоте в
//! метрах плюс 500: так помещаются и низменности ниже уровня моря.

use lf_core::geo::Theatre;
use lf_core::id::Id;

const SEA_LEVEL: i32 = 500;

pub(crate) fn read(png: &[u8], theatre: Theatre) -> Result<Vec<i16>, String> {
    let unreadable = |e: png::DecodingError| format!("картинка не читается: {e}");
    let mut reader = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .map_err(unreadable)?;
    let info = reader.info();
    let (width, height) = (theatre.width(), theatre.height());
    if (info.width as usize, info.height as usize) != (width, height) {
        return Err(format!(
            "размер {}×{}, а карта {width}×{height} клеток",
            info.width, info.height
        ));
    }
    if (info.color_type, info.bit_depth) != (png::ColorType::Grayscale, png::BitDepth::Sixteen) {
        return Err("нужна серая картинка, 16 бит на точку".to_owned());
    }
    let mut pixels = vec![0; width * height * 2];
    reader.next_frame(&mut pixels).map_err(unreadable)?;
    let mut heights = vec![0; theatre.cells()];
    for (index, pixel) in pixels.as_chunks::<2>().0.iter().enumerate() {
        let (x, from_north) = (index % width, index / width);
        let metres = i32::from(u16::from_be_bytes(*pixel)) - SEA_LEVEL;
        heights[theatre.cell(x, height - 1 - from_north).index()] =
            i16::try_from(metres).map_err(|_| format!("высота {metres} м невозможна"))?;
    }
    Ok(heights)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lf_core::geo::GeoPoint;

    fn theatre() -> Theatre {
        Theatre {
            center: GeoPoint::from_degrees(0.0, 0.0).unwrap(),
            tiles_x: 2,
            tiles_y: 1,
        }
    }

    fn picture(
        width: u32,
        height: u32,
        depth: png::BitDepth,
        value: impl Fn(u32, u32) -> u16,
    ) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, width, height);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(depth);
        let rows = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
        let pixels: Vec<u8> = rows
            .flat_map(|(x, y)| {
                let value = value(x, y).to_be_bytes();
                if depth == png::BitDepth::Sixteen {
                    value.to_vec()
                } else {
                    vec![value[1]]
                }
            })
            .collect();
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&pixels).unwrap();
        drop(writer);
        bytes
    }

    #[test]
    fn north_is_the_top_row() {
        let theatre = theatre();
        // Северный ряд лежит на 300 м, западный столбец ниже моря на 20 м, остальное на 100 м.
        let png = picture(128, 64, png::BitDepth::Sixteen, |x, y| match (x, y) {
            (0, _) => 480,
            (_, 0) => 800,
            _ => 600,
        });
        let heights = read(&png, theatre).unwrap();
        let at = |x: usize, y: usize| heights[theatre.cell(x, y).index()];
        assert_eq!((at(100, 63), at(100, 62), at(0, 63)), (300, 100, -20));
        assert_eq!((at(127, 0), at(0, 0)), (100, -20));
    }

    #[test]
    fn a_wrong_picture_is_explained() {
        let error = |png: &[u8]| read(png, theatre()).unwrap_err();
        let small = picture(64, 64, png::BitDepth::Sixteen, |_, _| 500);
        assert_eq!(error(&small), "размер 64×64, а карта 128×64 клеток");
        let shallow = picture(128, 64, png::BitDepth::Eight, |_, _| 50);
        assert_eq!(error(&shallow), "нужна серая картинка, 16 бит на точку");
        assert!(error(b"not a picture").starts_with("картинка не читается"));
        let whole = picture(128, 64, png::BitDepth::Sixteen, |x, y| (x * y) as u16);
        assert!(error(&whole[..whole.len() / 2]).starts_with("картинка не читается"));
        let high = picture(128, 64, png::BitDepth::Sixteen, |_, _| u16::MAX);
        assert_eq!(error(&high), "высота 65035 м невозможна");
    }
}
