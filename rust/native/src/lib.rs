#[allow(clippy::needless_pass_by_value)]
#[scarf::bridge]
pub mod jxl {
    use std::io::Cursor;
    use std::sync::{Mutex, MutexGuard, PoisonError};

    use jxl_oxide::{ImageStream, JxlImage, PixelFormat};
    use scarf::OwnedBytes;

    #[scarf(pod)]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct ImageInfo {
        pub width: u32,
        pub height: u32,
        pub frame_count: usize,
        pub has_alpha: bool,
        pub is_animated: bool,
    }

    #[scarf(pod)]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct FrameInfo {
        pub width: u32,
        pub height: u32,
        pub byte_len: usize,
        pub duration_ms: u32,
    }

    #[scarf(export)]
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum JxlError {
        Decode(String),
        FrameOutOfRange { frame: usize, count: usize },
        BufferTooSmall { need: usize, got: usize },
    }

    #[scarf(object)]
    pub struct Image {
        inner: Mutex<JxlImage>,
    }

    #[inline]
    fn f32_to_u8(v: f32) -> u8 {
        (v * 255.0 + 0.5).clamp(0.0, 255.0) as u8
    }

    fn decode_jxl(data: &[u8]) -> Result<JxlImage, JxlError> {
        let image = JxlImage::builder()
            .read(Cursor::new(data))
            .map_err(|e| JxlError::Decode(e.to_string()))?;
        if image.num_loaded_keyframes() == 0 {
            return Err(JxlError::Decode(
                "image contains no complete frames".to_string(),
            ));
        }
        Ok(image)
    }

    fn image_info(image: &JxlImage) -> ImageInfo {
        ImageInfo {
            width: image.width(),
            height: image.height(),
            frame_count: image.num_loaded_keyframes(),
            has_alpha: image.pixel_format().has_alpha(),
            is_animated: image.image_header().metadata.animation.is_some(),
        }
    }

    fn checked_rgba_layout(width: u32, height: u32) -> Result<usize, JxlError> {
        (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| {
                JxlError::Decode(format!(
                    "image dimensions {width}x{height} overflow RGBA buffer"
                ))
            })
    }

    fn frame_duration_ms(image: &JxlImage, duration_ticks: u32) -> u32 {
        let Some(anim) = &image.image_header().metadata.animation else {
            return 0;
        };
        if anim.tps_numerator == 0 || duration_ticks == 0 {
            return 0;
        }
        let num = u128::from(duration_ticks) * 1000 * u128::from(anim.tps_denominator);
        let den = u128::from(anim.tps_numerator);
        let ms = (num + den / 2) / den;
        u32::try_from(ms).unwrap_or(u32::MAX)
    }

    fn is_alpha_associated(image: &JxlImage) -> bool {
        image
            .image_header()
            .metadata
            .ec_info
            .iter()
            .find_map(|ec| ec.alpha_associated())
            .unwrap_or(false)
    }

    fn write_stream_to_rgba8(
        stream: &mut ImageStream<'_>,
        pixel_format: PixelFormat,
        alpha_associated: bool,
        width: usize,
        height: usize,
        dst: &mut [u8],
    ) {
        let row_bytes = width * 4;
        match pixel_format {
            PixelFormat::Rgba if !alpha_associated => {
                stream.write_to_buffer::<u8>(dst);
            }
            PixelFormat::Rgba => {
                let mut row = vec![0f32; width * 4];
                for y in 0..height {
                    stream.write_to_buffer::<f32>(&mut row);
                    let (src_px, _) = row.as_chunks::<4>();
                    let (dst_px, _) = dst[y * row_bytes..(y + 1) * row_bytes].as_chunks_mut::<4>();
                    for (s, d) in src_px.iter().zip(dst_px.iter_mut()) {
                        let a = s[3].clamp(0.0, 1.0);
                        if a > 0.0 {
                            *d = [
                                f32_to_u8(s[0] / a),
                                f32_to_u8(s[1] / a),
                                f32_to_u8(s[2] / a),
                                f32_to_u8(a),
                            ];
                        } else {
                            *d = [0, 0, 0, 0];
                        }
                    }
                }
            }
            PixelFormat::Rgb => {
                let mut row = vec![0u8; width * 3];
                for y in 0..height {
                    stream.write_to_buffer::<u8>(&mut row);
                    let (src_px, _) = row.as_chunks::<3>();
                    let (dst_px, _) = dst[y * row_bytes..(y + 1) * row_bytes].as_chunks_mut::<4>();
                    for (s, d) in src_px.iter().zip(dst_px.iter_mut()) {
                        *d = [s[0], s[1], s[2], 255];
                    }
                }
            }
            PixelFormat::Gray => {
                let mut row = vec![0u8; width];
                for y in 0..height {
                    stream.write_to_buffer::<u8>(&mut row);
                    let (dst_px, _) = dst[y * row_bytes..(y + 1) * row_bytes].as_chunks_mut::<4>();
                    for (&l, d) in row.iter().zip(dst_px.iter_mut()) {
                        *d = [l, l, l, 255];
                    }
                }
            }
            PixelFormat::Graya if !alpha_associated => {
                let mut row = vec![0u8; width * 2];
                for y in 0..height {
                    stream.write_to_buffer::<u8>(&mut row);
                    let (src_px, _) = row.as_chunks::<2>();
                    let (dst_px, _) = dst[y * row_bytes..(y + 1) * row_bytes].as_chunks_mut::<4>();
                    for (s, d) in src_px.iter().zip(dst_px.iter_mut()) {
                        *d = [s[0], s[0], s[0], s[1]];
                    }
                }
            }
            PixelFormat::Graya => {
                let mut row = vec![0f32; width * 2];
                for y in 0..height {
                    stream.write_to_buffer::<f32>(&mut row);
                    let (src_px, _) = row.as_chunks::<2>();
                    let (dst_px, _) = dst[y * row_bytes..(y + 1) * row_bytes].as_chunks_mut::<4>();
                    for (s, d) in src_px.iter().zip(dst_px.iter_mut()) {
                        let a = s[1].clamp(0.0, 1.0);
                        if a > 0.0 {
                            let l = f32_to_u8(s[0] / a);
                            *d = [l, l, l, f32_to_u8(a)];
                        } else {
                            *d = [0, 0, 0, 0];
                        }
                    }
                }
            }
            PixelFormat::Cmyk => {
                let mut row = vec![0f32; width * 4];
                for y in 0..height {
                    stream.write_to_buffer::<f32>(&mut row);
                    let (src_px, _) = row.as_chunks::<4>();
                    let (dst_px, _) = dst[y * row_bytes..(y + 1) * row_bytes].as_chunks_mut::<4>();
                    for (s, d) in src_px.iter().zip(dst_px.iter_mut()) {
                        let inv_k = 1.0 - s[3].clamp(0.0, 1.0);
                        *d = [
                            f32_to_u8((1.0 - s[0].clamp(0.0, 1.0)) * inv_k),
                            f32_to_u8((1.0 - s[1].clamp(0.0, 1.0)) * inv_k),
                            f32_to_u8((1.0 - s[2].clamp(0.0, 1.0)) * inv_k),
                            255,
                        ];
                    }
                }
            }
            PixelFormat::Cmyka => {
                let mut row = vec![0f32; width * 5];
                for y in 0..height {
                    stream.write_to_buffer::<f32>(&mut row);
                    let (src_px, _) = row.as_chunks::<5>();
                    let (dst_px, _) = dst[y * row_bytes..(y + 1) * row_bytes].as_chunks_mut::<4>();
                    for (s, d) in src_px.iter().zip(dst_px.iter_mut()) {
                        let inv_k = 1.0 - s[3].clamp(0.0, 1.0);
                        *d = [
                            f32_to_u8((1.0 - s[0].clamp(0.0, 1.0)) * inv_k),
                            f32_to_u8((1.0 - s[1].clamp(0.0, 1.0)) * inv_k),
                            f32_to_u8((1.0 - s[2].clamp(0.0, 1.0)) * inv_k),
                            f32_to_u8(s[4]),
                        ];
                    }
                }
            }
        }
    }

    fn render_frame_rgba_into(
        image: &JxlImage,
        frame_index: usize,
        dst: &mut [u8],
    ) -> Result<FrameInfo, JxlError> {
        let count = image.num_loaded_keyframes();
        if frame_index >= count {
            return Err(JxlError::FrameOutOfRange {
                frame: frame_index,
                count,
            });
        }

        let width = image.width();
        let height = image.height();
        let byte_len = checked_rgba_layout(width, height)?;
        if dst.len() < byte_len {
            return Err(JxlError::BufferTooSmall {
                need: byte_len,
                got: dst.len(),
            });
        }

        let render = image
            .render_frame(frame_index)
            .map_err(|e| JxlError::Decode(e.to_string()))?;
        let mut stream = render.stream();
        let render_w = stream.width();
        let render_h = stream.height();
        let render_byte_len = checked_rgba_layout(render_w, render_h)?;
        if dst.len() < render_byte_len {
            return Err(JxlError::BufferTooSmall {
                need: render_byte_len,
                got: dst.len(),
            });
        }

        let pixel_format = image.pixel_format();
        let alpha_associated = is_alpha_associated(image);
        write_stream_to_rgba8(
            &mut stream,
            pixel_format,
            alpha_associated,
            render_w as usize,
            render_h as usize,
            &mut dst[..render_byte_len],
        );

        Ok(FrameInfo {
            width: render_w,
            height: render_h,
            byte_len: render_byte_len,
            duration_ms: frame_duration_ms(image, render.duration()),
        })
    }

    impl Image {
        fn lock_inner(&self) -> MutexGuard<'_, JxlImage> {
            self.inner.lock().unwrap_or_else(PoisonError::into_inner)
        }

        #[scarf(export)]
        pub fn decode(data: &[u8]) -> Result<Self, JxlError> {
            Ok(Self {
                inner: Mutex::new(decode_jxl(data)?),
            })
        }

        #[scarf(export)]
        pub fn info(&self) -> ImageInfo {
            let image = self.lock_inner();
            image_info(&image)
        }

        #[scarf(export)]
        pub fn render_rgba(&self, frame_index: usize) -> Result<OwnedBytes, JxlError> {
            let image = self.lock_inner();
            let count = image.num_loaded_keyframes();
            if frame_index >= count {
                return Err(JxlError::FrameOutOfRange {
                    frame: frame_index,
                    count,
                });
            }
            let byte_len = checked_rgba_layout(image.width(), image.height())?;
            let mut buf = vec![0u8; byte_len];
            render_frame_rgba_into(&image, frame_index, &mut buf)?;
            Ok(OwnedBytes::new(buf))
        }

        #[scarf(export)]
        pub fn render_rgba_into(
            &self,
            frame_index: usize,
            dst: &mut [u8],
        ) -> Result<FrameInfo, JxlError> {
            let image = self.lock_inner();
            render_frame_rgba_into(&image, frame_index, dst)
        }
    }

    #[scarf(export)]
    pub fn probe(data: &[u8]) -> Result<ImageInfo, JxlError> {
        let image = decode_jxl(data)?;
        Ok(image_info(&image))
    }

    #[scarf(export)]
    pub fn decode_rgba(data: &[u8]) -> Result<OwnedBytes, JxlError> {
        Image::decode(data)?.render_rgba(0)
    }
}

#[cfg(test)]
mod tests {
    use super::jxl::{Image, JxlError, decode_rgba, probe};

    // Valid minimal JXL codestream from jxl-oxide's own test fixture.
    const SAMPLE_JXL: &[u8] = &[
        0xff, 0x0a, 0x30, 0x54, 0x10, 0x09, 0x08, 0x06, 0x01, 0x00, 0x78, 0x00, 0x4b, 0x38, 0x41,
        0x3c, 0xb6, 0x3a, 0x51, 0xfe, 0x00, 0x47, 0x1e, 0xa0, 0x85, 0xb8, 0x27, 0x1a, 0x48, 0x45,
        0x84, 0x1b, 0x71, 0x4f, 0xa8, 0x3e, 0x8e, 0x30, 0x03, 0x92, 0x84, 0x01,
    ];

    #[test]
    fn probes_and_decodes_sample_jxl() {
        let info = probe(SAMPLE_JXL).unwrap();
        assert!(info.width > 0);
        assert!(info.height > 0);
        assert_eq!(info.frame_count, 1);
        assert!(!info.is_animated);

        let expected_len = (info.width as usize) * (info.height as usize) * 4;
        let rgba = decode_rgba(SAMPLE_JXL).unwrap();
        assert_eq!(rgba.len(), expected_len);

        let img = Image::decode(SAMPLE_JXL).unwrap();
        assert_eq!(img.info(), info);

        let mut dst = vec![0u8; expected_len];
        let frame_info = img.render_rgba_into(0, &mut dst).unwrap();
        assert_eq!(frame_info.width, info.width);
        assert_eq!(frame_info.height, info.height);
        assert_eq!(frame_info.byte_len, expected_len);
        assert_eq!(frame_info.duration_ms, 0);
        assert_eq!(dst.as_slice(), &rgba[..]);
    }

    #[test]
    fn reports_typed_errors() {
        let img = Image::decode(SAMPLE_JXL).unwrap();
        let info = img.info();
        let need = (info.width as usize) * (info.height as usize) * 4;

        let mut small = vec![0u8; 4];
        assert_eq!(
            img.render_rgba_into(0, &mut small),
            Err(JxlError::BufferTooSmall { need, got: 4 })
        );

        assert_eq!(
            img.render_rgba_into(1, &mut vec![0u8; need]),
            Err(JxlError::FrameOutOfRange { frame: 1, count: 1 })
        );

        assert!(matches!(
            img.render_rgba(2),
            Err(JxlError::FrameOutOfRange { frame: 2, count: 1 })
        ));

        assert!(matches!(probe(b"not a jxl"), Err(JxlError::Decode(_))));
        assert!(matches!(
            Image::decode(b"not a jxl"),
            Err(JxlError::Decode(_))
        ));
    }
}
