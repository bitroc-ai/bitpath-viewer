//! Incremental decoding into the final RGBA allocation. Scaling takes place in
//! libwebp so a preview of a large VP8 image never needs a full-sized texture.
use super::load::{FULL, MAX_BYTES, budget_error};
use anyhow::{Result, anyhow, ensure};
use image::RgbaImage;
use libwebp_sys::{self as webp, VP8StatusCode::*};
use std::{fs::File, io::Read, path::Path, ptr};

struct Decoder(*mut webp::WebPIDecoder);

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: This guard owns the only decoder handle. All external
        // buffers and the config are still alive when the guard is dropped.
        unsafe { webp::WebPIDelete(self.0) };
    }
}

pub(super) fn decode(
    path: &Path,
    size: (u32, u32),
    target: (u32, u32),
    cancelled: &dyn Fn() -> bool,
    emit: &mut dyn FnMut(u32, RgbaImage),
) -> Result<RgbaImage> {
    const CHUNK: usize = 64 * 1024;
    ensure!(!cancelled(), "WebP load cancelled");
    let (w, h) = target;
    let mut file = File::open(path)?;
    let len = usize::try_from(file.metadata()?.len())?;
    ensure!(
        len as u64 <= MAX_BYTES
            && (1..=size.0).contains(&w)
            && (1..=size.1).contains(&h)
            && u64::from(w) * u64::from(h) <= FULL,
        budget_error()
    );

    // WebPIUpdate borrows the growing prefix instead of repeatedly copying
    // the compressed lossless bitstream into an internal append buffer.
    let mut input = Vec::new();
    input.try_reserve_exact(len)?;
    let mut read_more = |input: &mut Vec<u8>| -> Result<()> {
        ensure!(!cancelled(), "WebP load cancelled");
        let start = input.len();
        ensure!(start < len, "Truncated WebP image");
        input.resize((start + CHUNK).min(len), 0);
        file.read_exact(&mut input[start..])?;
        Ok(())
    };
    read_more(&mut input)?;
    ensure!(
        input.len() >= 12
            && &input[..4] == b"RIFF"
            && &input[8..12] == b"WEBP"
            && u64::from(u32::from_le_bytes(input[4..8].try_into()?)) + 8 <= len as u64,
        "Invalid WebP container"
    );
    let mut config = webp::WebPDecoderConfig::new().map_err(|_| anyhow!("WebP decoder ABI"))?;
    // A VP8X container can include a large ICC profile before the payload.
    // For oversized sources, establish the codec before starting any decode.
    let large = u64::from(size.0) * u64::from(size.1) > FULL;
    loop {
        // SAFETY: input is initialized for its full length. No pointer is retained.
        let status =
            unsafe { webp::WebPGetFeatures(input.as_ptr(), input.len(), &mut config.input) };
        ensure!(
            status == VP8_STATUS_OK && config.input.has_animation == 0,
            "Invalid or animated WebP image"
        );
        if !large || config.input.format != 0 {
            break;
        }
        let threshold = input.len() * 2;
        read_more(&mut input)?;
        while input.len() < len.min(threshold) {
            read_more(&mut input)?;
        }
    }
    ensure!(
        (config.input.width as u32, config.input.height as u32) == size,
        "WebP dimensions changed during loading"
    );
    // Lossless decoding and compressed alpha can allocate full-sized working
    // buffers even when output is scaled.
    ensure!(
        !large || (config.input.format == 1 && config.input.has_alpha == 0),
        budget_error()
    );

    let stride = w as usize * 4;
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(stride * h as usize)?;
    pixels.resize(stride * h as usize, 0);
    config.options.use_scaling = i32::from(size != target);
    config.options.scaled_width = w as i32;
    config.options.scaled_height = h as i32;
    config.output.colorspace = webp::WEBP_CSP_MODE::MODE_RGBA;
    config.output.is_external_memory = 1;
    config.output.u.RGBA = webp::WebPRGBABuffer {
        rgba: pixels.as_mut_ptr(),
        stride: stride as i32,
        size: pixels.len(),
    };
    // SAFETY: config and pixels remain in place until Decoder is destroyed.
    // The externally owned output is freed only by Vec, not by libwebp.
    let handle = unsafe { webp::WebPIDecode(ptr::null(), 0, &mut config) };
    ensure!(!handle.is_null(), "WebP initialization failed");
    let decoder = Decoder(handle);
    let mut sent = 0;
    loop {
        // SAFETY: WebPIUpdate gets an initialized, non-shrinking prefix. Its
        // storage stays allocated through WebPIDelete, including on cancellation.
        let status = unsafe { webp::WebPIUpdate(decoder.0, input.as_ptr(), input.len()) };
        ensure!(
            matches!(status, VP8_STATUS_OK | VP8_STATUS_SUSPENDED),
            "WebP decode failed: {status:?}"
        );
        ensure!(!cancelled(), "WebP load cancelled");
        if size != target {
            let mut rows = 0;
            // SAFETY: rows is writable; unused fields may be null. The decoder
            // is synchronous, so only its completed rows are read between calls.
            unsafe {
                webp::WebPIDecodedArea(
                    decoder.0,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    &mut rows,
                )
            };
            let rows = u32::try_from(rows)?;
            ensure!(
                rows <= h && (status != VP8_STATUS_OK || rows == h),
                "Invalid WebP output height"
            );
            if rows > sent && (sent == 0 || rows - sent >= 64 || rows == h) {
                // Highly compressible inputs can yield an entire image from
                // one chunk. Bound each upload even in that case.
                while sent < rows {
                    ensure!(!cancelled(), "WebP load cancelled");
                    let end = (sent + 128).min(rows);
                    let bytes = pixels[sent as usize * stride..end as usize * stride].to_vec();
                    emit(sent, RgbaImage::from_raw(w, end - sent, bytes).unwrap());
                    sent = end;
                }
            }
        }
        if status == VP8_STATUS_OK {
            break;
        }
        read_more(&mut input)?;
    }
    drop(decoder);
    Ok(RgbaImage::from_raw(w, h, pixels).unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, fs};

    #[test]
    fn oversized_lossless_is_rejected_before_allocating_pixels() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("oversized.webp");
        // VP8L bitstream header for a 9000 x 9000 image, with no pixel data.
        let mut data = b"RIFF\x12\0\0\0WEBPVP8L\x05\0\0\0\x2f".to_vec();
        data.extend_from_slice(&(8999u32 | (8999 << 14)).to_le_bytes());
        data.push(0);
        fs::write(&path, data)?;
        let result = decode(
            &path,
            (9000, 9000),
            (32, 32),
            &|| false,
            &mut |_, _| unreachable!(),
        );
        assert!(result.unwrap_err().is::<crate::i18n::Text>());
        Ok(())
    }

    #[test]
    fn lossless_preserves_alpha_and_rejects_changed_or_truncated_input() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("rgba.webp");
        let image = RgbaImage::from_pixel(45, 37, image::Rgba([13, 89, 123, 128]));
        image.save(&path)?;
        let size = image.dimensions();
        let full = decode(&path, size, size, &|| false, &mut |_, _| unreachable!())?;
        assert_eq!(full, image);
        let mut emitted = Vec::new();
        let preview = decode(&path, size, (11, 9), &|| false, &mut |_, band| {
            emitted.extend(band.into_raw())
        })?;
        assert_eq!(&emitted, preview.as_raw());
        assert_eq!(preview.get_pixel(0, 0)[3], 128);
        assert!(decode(&path, (60, 37), size, &|| false, &mut |_, _| {}).is_err());
        let data = fs::read(&path)?;
        fs::write(&path, &data[..data.len() / 2])?;
        assert!(decode(&path, size, size, &|| false, &mut |_, _| {}).is_err());
        Ok(())
    }

    #[test]
    fn lossy_preview_streams_contiguous_rows_and_honors_cancellation() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("lossy.webp");
        let size = (256, 640);
        let mut seed = 7u32;
        let rgb = (0..size.0 * size.1 * 3)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            })
            .collect::<Vec<_>>();
        let mut data = ptr::null_mut();
        // SAFETY: rgb contains height rows of width * 3 bytes. Copy the
        // encoder-owned bytes to disk before freeing the returned buffer.
        unsafe {
            let len = webp::WebPEncodeRGB(
                rgb.as_ptr(),
                size.0 as i32,
                size.1 as i32,
                size.0 as i32 * 3,
                90.,
                &mut data,
            );
            ensure!(
                len > 0 && !data.is_null(),
                "WebP test fixture encoding failed"
            );
            let result = fs::write(&path, std::slice::from_raw_parts(data, len));
            webp::WebPFree(data.cast());
            result?;
        }
        let target = (160, 400);
        let mut emitted = Vec::new();
        let mut count = 0;
        let mut next = 0;
        let preview = decode(&path, size, target, &|| false, &mut |y, band| {
            assert_eq!(y, next);
            assert_eq!(band.width(), target.0);
            next += band.height();
            emitted.extend(band.into_raw());
            count += 1;
        })?;
        assert!(count > 1);
        assert_eq!(&emitted, preview.as_raw());
        let cancelled = Cell::new(false);
        assert!(
            decode(&path, size, target, &|| cancelled.get(), &mut |_, _| {
                cancelled.set(true)
            })
            .is_err()
        );
        assert!(cancelled.get());
        Ok(())
    }
}
