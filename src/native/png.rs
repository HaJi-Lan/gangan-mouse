use ::png::{ColorType, Decoder, Transformations};
use std::io::Cursor;

pub(super) fn decode_rgb(data: &[u8]) -> Result<(usize, usize, Vec<u8>), String> {
    let mut decoder = Decoder::new(Cursor::new(data));
    decoder.set_transformations(Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|error| format!("invalid ADB PNG: {error}"))?;
    let width = reader.info().width as usize;
    let height = reader.info().height as usize;
    let rgb_size = super::image_len(width, height)?;
    let size = reader.output_buffer_size()
        .filter(|&size| size <= rgb_size / 3 * 4)
        .ok_or("invalid ADB PNG buffer size")?;
    let mut pixels = vec![0; size];
    let frame = reader.next_frame(&mut pixels).map_err(|error| format!("invalid ADB PNG: {error}"))?;
    pixels.truncate(frame.buffer_size());
    let rgb = match frame.color_type {
        ColorType::Rgb => pixels,
        ColorType::Rgba => pixels.chunks_exact(4).flat_map(|pixel| [pixel[0], pixel[1], pixel[2]]).collect(),
        ColorType::Grayscale => pixels.iter().flat_map(|&value| [value; 3]).collect(),
        ColorType::GrayscaleAlpha => pixels.chunks_exact(2).flat_map(|pixel| [pixel[0]; 3]).collect(),
        ColorType::Indexed => return Err("unexpanded ADB PNG palette".into()),
    };
    if rgb.len() != rgb_size {
        return Err("ADB PNG frame dimensions do not match the image".into());
    }
    Ok((width, height, rgb))
}
