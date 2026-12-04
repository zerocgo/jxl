use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};
use std::thread;

struct OffloadState<T> {
    result: Option<T>,
    waker: Option<Waker>,
}

struct OffloadFuture<F, T> {
    job: Option<F>,
    state: Arc<Mutex<OffloadState<T>>>,
}

impl<F, T> Unpin for OffloadFuture<F, T> {}

impl<F, T> OffloadFuture<F, T>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    fn new(job: F) -> Self {
        Self {
            job: Some(job),
            state: Arc::new(Mutex::new(OffloadState {
                result: None,
                waker: None,
            })),
        }
    }
}

impl<F, T> Future for OffloadFuture<F, T>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    type Output = T;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(value) = state.result.take() {
                return Poll::Ready(value);
            }
            state.waker = Some(cx.waker().clone());
        }

        if let Some(job) = self.job.take() {
            let state = Arc::clone(&self.state);
            thread::spawn(move || {
                let value = job();
                let waker = {
                    let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                    guard.result = Some(value);
                    guard.waker.take()
                };
                if let Some(waker) = waker {
                    waker.wake();
                }
            });
        }

        Poll::Pending
    }
}

#[allow(clippy::needless_pass_by_value)]
#[scarf::bridge]
pub mod jxl {
    use std::io::Cursor;
    use std::sync::{Mutex, MutexGuard, PoisonError};

    use jxl_oxide::color::ColourEncoding;
    use jxl_oxide::{
        CropInfo, EnumColourEncoding, ImageStream, JxlImage, Moxcms, PixelFormat, RenderingIntent,
    };
    use scarf::OwnedBytes;

    use super::OffloadFuture;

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

    #[scarf(pod)]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct CropRegion {
        pub x: u32,
        pub y: u32,
        pub width: u32,
        pub height: u32,
    }

    #[scarf(export)]
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum JxlError {
        Decode(String),
        FrameOutOfRange {
            frame: usize,
            count: usize,
        },
        BufferTooSmall {
            need: usize,
            got: usize,
        },
        InvalidCrop {
            x: u32,
            y: u32,
            width: u32,
            height: u32,
            image_width: u32,
            image_height: u32,
        },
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
        let mut image = JxlImage::builder()
            .read(Cursor::new(data))
            .map_err(|e| JxlError::Decode(e.to_string()))?;
        if image.num_loaded_keyframes() == 0 {
            return Err(JxlError::Decode(
                "image contains no complete frames".to_string(),
            ));
        }

        // Pure-Rust ICC color management via moxcms so Display-P3, AdobeRGB,
        // CMYK, and wide-gamut ICC JXL images decode accurately to sRGB.
        image.set_cms(Moxcms);
        let intent = match &image.image_header().metadata.colour_encoding {
            ColourEncoding::Enum(encoding) => encoding.rendering_intent,
            ColourEncoding::IccProfile(_) => RenderingIntent::Relative,
        };
        if image.pixel_format().is_grayscale() {
            image.request_color_encoding(EnumColourEncoding::gray_srgb(intent));
        } else {
            image.request_color_encoding(EnumColourEncoding::srgb(intent));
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

    fn validate_crop(
        crop: CropRegion,
        image_width: u32,
        image_height: u32,
    ) -> Result<(), JxlError> {
        let x_end = crop.x.checked_add(crop.width);
        let y_end = crop.y.checked_add(crop.height);
        let valid = crop.width > 0
            && crop.height > 0
            && x_end.is_some_and(|end| end <= image_width)
            && y_end.is_some_and(|end| end <= image_height);
        if !valid {
            return Err(JxlError::InvalidCrop {
                x: crop.x,
                y: crop.y,
                width: crop.width,
                height: crop.height,
                image_width,
                image_height,
            });
        }
        Ok(())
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

    fn render_frame_region_rgba_into(
        image: &JxlImage,
        frame_index: usize,
        expected_w: u32,
        expected_h: u32,
        dst: &mut [u8],
    ) -> Result<FrameInfo, JxlError> {
        let count = image.num_loaded_keyframes();
        if frame_index >= count {
            return Err(JxlError::FrameOutOfRange {
                frame: frame_index,
                count,
            });
        }

        let byte_len = checked_rgba_layout(expected_w, expected_h)?;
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

    fn render_frame_rgba_into(
        image: &JxlImage,
        frame_index: usize,
        dst: &mut [u8],
    ) -> Result<FrameInfo, JxlError> {
        render_frame_region_rgba_into(image, frame_index, image.width(), image.height(), dst)
    }

    fn render_cropped_frame_rgba_into(
        image: &mut JxlImage,
        frame_index: usize,
        crop: CropRegion,
        dst: &mut [u8],
    ) -> Result<FrameInfo, JxlError> {
        let count = image.num_loaded_keyframes();
        if frame_index >= count {
            return Err(JxlError::FrameOutOfRange {
                frame: frame_index,
                count,
            });
        }
        validate_crop(crop, image.width(), image.height())?;

        let byte_len = checked_rgba_layout(crop.width, crop.height)?;
        if dst.len() < byte_len {
            return Err(JxlError::BufferTooSmall {
                need: byte_len,
                got: dst.len(),
            });
        }

        let prev_region = image.current_image_region();
        let crop_info = CropInfo {
            width: crop.width,
            height: crop.height,
            left: crop.x,
            top: crop.y,
        };
        let changed = prev_region != crop_info;
        if changed {
            image.set_image_region(crop_info);
        }
        let result =
            render_frame_region_rgba_into(image, frame_index, crop.width, crop.height, dst);
        if changed {
            image.set_image_region(prev_region);
        }
        result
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

        #[scarf(export)]
        pub fn render_cropped_rgba(
            &self,
            frame_index: usize,
            crop: CropRegion,
        ) -> Result<OwnedBytes, JxlError> {
            let mut image = self.lock_inner();
            let count = image.num_loaded_keyframes();
            if frame_index >= count {
                return Err(JxlError::FrameOutOfRange {
                    frame: frame_index,
                    count,
                });
            }
            validate_crop(crop, image.width(), image.height())?;
            let byte_len = checked_rgba_layout(crop.width, crop.height)?;
            let mut buf = vec![0u8; byte_len];
            render_cropped_frame_rgba_into(&mut image, frame_index, crop, &mut buf)?;
            Ok(OwnedBytes::new(buf))
        }

        #[scarf(export)]
        pub fn render_cropped_rgba_into(
            &self,
            frame_index: usize,
            crop: CropRegion,
            dst: &mut [u8],
        ) -> Result<FrameInfo, JxlError> {
            let mut image = self.lock_inner();
            render_cropped_frame_rgba_into(&mut image, frame_index, crop, dst)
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

    #[scarf(export)]
    pub async fn decode_rgba_async(data: Vec<u8>) -> Result<OwnedBytes, JxlError> {
        OffloadFuture::new(move || decode_rgba(&data)).await
    }
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::pin;
    use std::sync::{Arc, Condvar, Mutex};
    use std::task::{Context, Poll, Wake, Waker};

    use super::jxl::{CropRegion, Image, JxlError, decode_rgba, decode_rgba_async, probe};

    // Valid minimal JXL codestream from jxl-oxide's own test fixture.
    const SAMPLE_JXL: &[u8] = &[
        0xff, 0x0a, 0x30, 0x54, 0x10, 0x09, 0x08, 0x06, 0x01, 0x00, 0x78, 0x00, 0x4b, 0x38, 0x41,
        0x3c, 0xb6, 0x3a, 0x51, 0xfe, 0x00, 0x47, 0x1e, 0xa0, 0x85, 0xb8, 0x27, 0x1a, 0x48, 0x45,
        0x84, 0x1b, 0x71, 0x4f, 0xa8, 0x3e, 0x8e, 0x30, 0x03, 0x92, 0x84, 0x01,
    ];

    fn wrap_isobmff(codestream: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(12 + 20 + 8 + codestream.len());
        out.extend_from_slice(b"\x00\x00\x00\x0cJXL \x0d\x0a\x87\x0a");
        out.extend_from_slice(b"\x00\x00\x00\x14ftypjxl \x00\x00\x00\x00jxl ");
        let box_len = (8 + codestream.len()) as u32;
        out.extend_from_slice(&box_len.to_be_bytes());
        out.extend_from_slice(b"jxlc");
        out.extend_from_slice(codestream);
        out
    }

    fn block_on<F: Future>(fut: F) -> F::Output {
        struct Notify {
            ready: Mutex<bool>,
            cvar: Condvar,
        }
        impl Wake for Notify {
            fn wake(self: Arc<Self>) {
                let mut ready = self.ready.lock().unwrap();
                *ready = true;
                self.cvar.notify_one();
            }
        }
        let notify = Arc::new(Notify {
            ready: Mutex::new(false),
            cvar: Condvar::new(),
        });
        let waker = Waker::from(Arc::clone(&notify));
        let mut cx = Context::from_waker(&waker);
        let mut fut = pin!(fut);
        loop {
            match fut.as_mut().poll(&mut cx) {
                Poll::Ready(val) => return val,
                Poll::Pending => {
                    let mut ready = notify.ready.lock().unwrap();
                    while !*ready {
                        ready = notify.cvar.wait(ready).unwrap();
                    }
                    *ready = false;
                }
            }
        }
    }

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

        // ISOBMFF container decodes identically
        let container = wrap_isobmff(SAMPLE_JXL);
        assert_eq!(probe(&container).unwrap(), info);
        assert_eq!(&decode_rgba(&container).unwrap()[..], &rgba[..]);
    }

    #[test]
    fn cropped_decode_matches_full_image_subrect() {
        let img = Image::decode(SAMPLE_JXL).unwrap();
        let info = img.info();
        let full = img.render_rgba(0).unwrap();

        let crop = CropRegion {
            x: 1.min(info.width.saturating_sub(1)),
            y: 1.min(info.height.saturating_sub(1)),
            width: (info.width / 2).max(1),
            height: (info.height / 2).max(1),
        };
        let crop_bytes = (crop.width as usize) * (crop.height as usize) * 4;
        let mut dst = vec![0u8; crop_bytes];
        let frame_info = img.render_cropped_rgba_into(0, crop, &mut dst).unwrap();
        assert_eq!(frame_info.width, crop.width);
        assert_eq!(frame_info.height, crop.height);
        assert_eq!(frame_info.byte_len, crop_bytes);

        let owned_crop = img.render_cropped_rgba(0, crop).unwrap();
        assert_eq!(dst.as_slice(), &owned_crop[..]);

        for row in 0..crop.height as usize {
            let src_start =
                (((crop.y as usize) + row) * (info.width as usize) + (crop.x as usize)) * 4;
            let src_end = src_start + (crop.width as usize) * 4;
            let dst_start = row * (crop.width as usize) * 4;
            let dst_end = dst_start + (crop.width as usize) * 4;
            assert_eq!(&dst[dst_start..dst_end], &full[src_start..src_end]);
        }

        // Subsequent full-frame render still returns the entire image.
        let after = img.render_rgba(0).unwrap();
        assert_eq!(&after[..], &full[..]);
    }

    #[test]
    fn async_decode_matches_sync_decode() {
        let expected = decode_rgba(SAMPLE_JXL).unwrap();
        let got = block_on(decode_rgba_async(SAMPLE_JXL.to_vec())).unwrap();
        assert_eq!(&got[..], &expected[..]);

        let err = block_on(decode_rgba_async(b"not a jxl".to_vec()));
        assert!(matches!(err, Err(JxlError::Decode(_))));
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

        // Invalid crop regions: zero size, out of bounds, u32 overflow
        for bad_crop in [
            CropRegion {
                x: 0,
                y: 0,
                width: 0,
                height: 1,
            },
            CropRegion {
                x: 0,
                y: 0,
                width: 1,
                height: 0,
            },
            CropRegion {
                x: info.width,
                y: 0,
                width: 1,
                height: 1,
            },
            CropRegion {
                x: 0,
                y: info.height,
                width: 1,
                height: 1,
            },
            CropRegion {
                x: u32::MAX,
                y: 0,
                width: 2,
                height: 1,
            },
        ] {
            let err = img.render_cropped_rgba_into(0, bad_crop, &mut vec![0u8; need]);
            assert_eq!(
                err,
                Err(JxlError::InvalidCrop {
                    x: bad_crop.x,
                    y: bad_crop.y,
                    width: bad_crop.width,
                    height: bad_crop.height,
                    image_width: info.width,
                    image_height: info.height,
                })
            );
            assert!(matches!(
                img.render_cropped_rgba(0, bad_crop),
                Err(JxlError::InvalidCrop { .. })
            ));
        }

        assert!(matches!(probe(b"not a jxl"), Err(JxlError::Decode(_))));
        assert!(matches!(
            Image::decode(b"not a jxl"),
            Err(JxlError::Decode(_))
        ));
    }
}
