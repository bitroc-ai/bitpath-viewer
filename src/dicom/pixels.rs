use super::*;
use dicom_pixeldata::{PhotometricInterpretation, PixelDecoder, PixelRepresentation};

const MAX_PIXELS: usize = 16_777_216;
const MAX_OBJECT_BYTES: u64 = 384 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum VoiFunction {
    Linear,
    LinearExact,
    Sigmoid,
    Lookup,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    pub center: f32,
    pub width: f32,
    pub function: VoiFunction,
}

#[derive(Debug)]
pub struct Lookup {
    pub first: i32,
    pub maximum: f32,
    pub values: Vec<u16>,
}

#[derive(Debug)]
pub struct GrayFrame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<f32>,
    pub bits: u16,
    pub signed: bool,
    pub invert: bool,
    pub units: Option<String>,
    pub default_window: Window,
    pub windows: Vec<(Text, Window)>,
    pub voi: Option<Lookup>,
    pub range: [f32; 2],
}

impl GrayFrame {
    pub fn byte_len(&self) -> usize {
        self.pixels.len() * size_of::<f32>()
            + self
                .voi
                .as_ref()
                .map_or(0, |lut| lut.values.len() * size_of::<u16>())
    }
}

#[derive(Clone, Debug)]
pub enum DisplayFrame {
    Gray(Arc<GrayFrame>),
    Color(Arc<image::RgbaImage>),
}

impl DisplayFrame {
    pub fn byte_len(&self) -> usize {
        match self {
            Self::Gray(frame) => frame.byte_len(),
            Self::Color(image) => image.len(),
        }
    }
}

#[derive(Default)]
pub struct Decoder {
    object: Option<(Arc<PathBuf>, DefaultDicomObject)>,
}

impl Decoder {
    pub fn decode(&mut self, frame: &FrameRef) -> Result<GrayFrame> {
        let object = self.object(frame)?;
        decode_frame(object, frame).with_context(|| frame_context(frame))
    }

    pub fn display(&mut self, frame: &FrameRef) -> Result<DisplayFrame> {
        let object = self.object(frame)?;
        let pi = text(object, t::PHOTOMETRIC_INTERPRETATION).unwrap_or_default();
        if integer(object, t::SAMPLES_PER_PIXEL) == Some(1)
            && matches!(pi.as_str(), "MONOCHROME1" | "MONOCHROME2")
        {
            return decode_frame(object, frame)
                .map(|f| DisplayFrame::Gray(Arc::new(f)))
                .with_context(|| frame_context(frame));
        }
        decode_color(object, frame, &pi)
            .map(|f| DisplayFrame::Color(Arc::new(f)))
            .with_context(|| frame_context(frame))
    }

    fn object(&mut self, frame: &FrameRef) -> Result<&DefaultDicomObject> {
        let syntax = frame.syntax.as_ref();
        ensure!(
            can_decode(syntax),
            Text::pair(
                format!("没有适用于此 DICOM 传输语法的像素解码器：{syntax}"),
                format!("No pixel decoder is available for transfer syntax {syntax}")
            )
        );
        if self
            .object
            .as_ref()
            .is_none_or(|(path, _)| path != &frame.path)
        {
            self.object = None;
            ensure!(
                std::fs::metadata(&*frame.path)?.len() <= MAX_OBJECT_BYTES,
                Text::pair(
                    "DICOM 文件大小超出单对象读取预算",
                    "DICOM file exceeds the size limit for a single object"
                )
            );
            self.object = Some((frame.path.clone(), open(&frame.path, false)?));
        }
        Ok(&self.object.as_ref().unwrap().1)
    }
}

fn frame_context(frame: &FrameRef) -> Text {
    let n = frame.frame + 1;
    let syntax = &frame.syntax;
    Text::pair(
        format!("解码第 {n} 帧（传输语法 {syntax}）"),
        format!("Couldn’t decode frame {n} (transfer syntax {syntax})"),
    )
}

fn decode_color(obj: &DefaultDicomObject, frame: &FrameRef, pi: &str) -> Result<image::RgbaImage> {
    let [w, h] = frame.size;
    ensure!(
        u64::from(w) * u64::from(h) <= MAX_PIXELS as u64,
        Text::pair(
            "DICOM 帧尺寸超出解码预算",
            "DICOM frame exceeds the decoder’s size limit"
        )
    );
    let bits = integer(obj, t::BITS_ALLOCATED).unwrap_or(0);
    ensure!(
        pi == "RGB"
            && integer(obj, t::SAMPLES_PER_PIXEL) == Some(3)
            && bits == 8
            && integer(obj, t::BITS_STORED) == Some(8)
            && integer(obj, t::HIGH_BIT) == Some(7)
            && integer(obj, t::PIXEL_REPRESENTATION) == Some(0)
            && matches!(integer(obj, t::PLANAR_CONFIGURATION), Some(0 | 1)),
        Text::pair(
            format!("暂不支持此像素格式（{pi}，{bits} bit）"),
            format!("Unsupported pixel format ({pi}, {bits} bit)")
        )
    );
    let decoded = obj.decode_pixel_data_frame(frame.frame)?;
    ensure!(
        matches!(
            decoded.photometric_interpretation(),
            PhotometricInterpretation::Rgb
        ) && decoded.bits_allocated() == 8
            && decoded.samples_per_pixel() == 3,
        Text::pair(
            "解码后的 RGB 像素格式与头部不符",
            "Decoded RGB layout differs from the DICOM header"
        )
    );
    let bytes = decoded.frame_data(0)?;
    let n = (w * h) as usize;
    ensure!(
        bytes.len() == 3 * n,
        Text::pair("RGB 像素长度不符", "Unexpected RGB pixel length")
    );
    let planar = decoded.planar_configuration() == dicom_pixeldata::PlanarConfiguration::PixelFirst;
    Ok(image::RgbaImage::from_fn(w, h, |x, y| {
        let i = (y * w + x) as usize;
        if planar {
            image::Rgba([bytes[i], bytes[n + i], bytes[2 * n + i], 255])
        } else {
            image::Rgba([bytes[3 * i], bytes[3 * i + 1], bytes[3 * i + 2], 255])
        }
    }))
}

fn decode_frame(obj: &DefaultDicomObject, frame: &FrameRef) -> Result<GrayFrame> {
    let w = u32::try_from(
        integer(obj, t::COLUMNS).context(Text::pair("缺少 Columns", "Missing Columns"))?,
    )?;
    let h = u32::try_from(integer(obj, t::ROWS).context(Text::pair("缺少 Rows", "Missing Rows"))?)?;
    let count = usize::try_from(u64::from(w) * u64::from(h))?;
    ensure!(
        count > 0 && count <= MAX_PIXELS,
        Text::pair(
            "DICOM 帧尺寸超出解码预算",
            "DICOM frame exceeds the decoder’s size limit"
        )
    );
    ensure!(
        integer(obj, t::SAMPLES_PER_PIXEL) == Some(1),
        Text::pair(
            "首版支持单通道灰阶 DICOM",
            "Only single-channel grayscale DICOM images are supported"
        )
    );
    let allocated = u16::try_from(
        integer(obj, t::BITS_ALLOCATED)
            .context(Text::pair("缺少 Bits Allocated", "Missing Bits Allocated"))?,
    )?;
    let stored = u16::try_from(
        integer(obj, t::BITS_STORED)
            .context(Text::pair("缺少 Bits Stored", "Missing Bits Stored"))?,
    )?;
    let high = u16::try_from(
        integer(obj, t::HIGH_BIT).context(Text::pair("缺少 High Bit", "Missing High Bit"))?,
    )?;
    let (shift, mask) = bit_layout(allocated, stored, high)?;
    let pi = text(obj, t::PHOTOMETRIC_INTERPRETATION).context(Text::pair(
        "缺少 Photometric Interpretation",
        "Missing Photometric Interpretation",
    ))?;
    ensure!(
        matches!(pi.as_str(), "MONOCHROME1" | "MONOCHROME2"),
        Text::pair(
            format!("DICOM 灰阶极性无法显示：{pi}"),
            format!("Unsupported grayscale photometric interpretation: {pi}")
        )
    );
    let signed = match integer(obj, t::PIXEL_REPRESENTATION) {
        Some(0) => false,
        Some(1) => true,
        _ => bail!(Text::pair(
            "Pixel Representation 无效",
            "Invalid Pixel Representation"
        )),
    };

    let per = items(obj, t::PER_FRAME_FUNCTIONAL_GROUPS_SEQUENCE).get(frame.frame as usize);
    let shared = first(obj, t::SHARED_FUNCTIONAL_GROUPS_SEQUENCE);
    let fx = |tag| {
        functional(
            obj,
            shared,
            per,
            t::PIXEL_VALUE_TRANSFORMATION_SEQUENCE,
            tag,
        )
    };
    let slope = fx(t::RESCALE_SLOPE)
        .and_then(|o| numbers::<1>(o, t::RESCALE_SLOPE))
        .map_or(1.0, |v| v[0]);
    let intercept = fx(t::RESCALE_INTERCEPT)
        .and_then(|o| numbers::<1>(o, t::RESCALE_INTERCEPT))
        .map_or(0.0, |v| v[0]);
    ensure!(
        slope != 0.0,
        Text::pair("Rescale Slope 不可为零", "Rescale Slope must be nonzero")
    );
    let modality_lut = first(obj, t::MODALITY_LUT_SEQUENCE)
        .map(|o| lookup(o, signed))
        .transpose()?;
    let units = if let Some(item) = first(obj, t::MODALITY_LUT_SEQUENCE) {
        text(item, t::MODALITY_LUT_TYPE).filter(|value| value != "US")
    } else {
        fx(t::RESCALE_TYPE)
            .and_then(|o| text(o, t::RESCALE_TYPE))
            .filter(|value| value != "US")
            .or_else(|| confirmed_classic_hu(obj, frame, slope, intercept).then(|| "HU".to_owned()))
    };

    let pad_low = integer(obj, t::PIXEL_PADDING_VALUE);
    let pad_high = integer(obj, t::PIXEL_PADDING_RANGE_LIMIT).or(pad_low);
    let padding = pad_low.zip(pad_high).map(|(a, b)| a.min(b)..=a.max(b));
    let mut pixels = Vec::with_capacity(count);
    let mut range = [f32::INFINITY, f32::NEG_INFINITY];
    let mut push = |raw| {
        let value = stored_value(raw, stored, shift, mask, signed);
        let physical = if let Some(lut) = &modality_lut {
            let at =
                (i64::from(value) - i64::from(lut.first)).clamp(0, lut.values.len() as i64 - 1);
            f32::from(lut.values[at as usize])
        } else {
            (f64::from(value) * slope + intercept) as f32
        };
        if !physical.is_finite() || padding.as_ref().is_some_and(|range| range.contains(&value)) {
            pixels.push(f32::NAN);
        } else {
            range[0] = range[0].min(physical);
            range[1] = range[1].max(physical);
            pixels.push(physical);
        }
    };
    if allocated == 1 {
        let raw = obj.element(t::PIXEL_DATA)?.value();
        let Value::Primitive(raw) = raw else {
            bail!(Text::pair(
                "封装的 1 位像素暂无法解码",
                "Encapsulated 1-bit pixel data is unsupported"
            ));
        };
        let bytes = raw.to_bytes();
        let start = (frame.frame as usize)
            .checked_mul(count)
            .context(Text::pair("DICOM 位偏移溢出", "DICOM bit offset overflow"))?;
        let end = start
            .checked_add(count)
            .context(Text::pair("DICOM 位偏移溢出", "DICOM bit offset overflow"))?;
        ensure!(
            end.div_ceil(8) <= bytes.len(),
            Text::pair("DICOM 像素数据长度不足", "Incomplete DICOM pixel data")
        );
        for i in start..end {
            push(u32::from((bytes[i / 8] >> (i % 8)) & 1));
        }
    } else {
        let decoded = obj.decode_pixel_data_frame(frame.frame)?;
        ensure!(
            decoded.pixel_representation()
                == if signed {
                    PixelRepresentation::Signed
                } else {
                    PixelRepresentation::Unsigned
                },
            Text::pair(
                "解码后的像素符号与头部不符",
                "Decoded pixel signedness differs from the DICOM header"
            )
        );
        ensure!(
            matches!(
                decoded.photometric_interpretation(),
                PhotometricInterpretation::Monochrome1 | PhotometricInterpretation::Monochrome2
            ),
            Text::pair(
                "像素解码器返回了非灰阶帧",
                "The pixel decoder returned a color frame"
            )
        );
        let bytes = decoded.data();
        ensure!(
            bytes.len() >= count * usize::from(allocated / 8),
            Text::pair("DICOM 像素数据长度不足", "Incomplete DICOM pixel data")
        );
        if allocated == 8 {
            bytes.iter().take(count).for_each(|v| push(u32::from(*v)));
        } else {
            bytes
                .chunks_exact(2)
                .take(count)
                .for_each(|v| push(u32::from(u16::from_ne_bytes([v[0], v[1]]))));
        }
    }
    ensure!(
        pixels.len() == count,
        Text::pair(
            "DICOM 帧解码尺寸不符",
            "Decoded frame dimensions differ from the DICOM header"
        )
    );
    if !range[0].is_finite() {
        range = [0.0, 1.0];
    }

    let presentation = text(obj, t::PRESENTATION_LUT_SHAPE);
    let invert = match presentation.as_deref() {
        Some("INVERSE") => true,
        Some("IDENTITY" | "LIN OD") => false,
        _ => pi == "MONOCHROME1",
    };
    let voi_item = functional(
        obj,
        shared,
        per,
        t::FRAME_VOILUT_SEQUENCE,
        t::VOILUT_SEQUENCE,
    );
    let voi = voi_item
        .and_then(|o| first(o, t::VOILUT_SEQUENCE))
        .map(|item| lookup(item, signed || range[0] < 0.0))
        .transpose()?;
    let voifn = functional(
        obj,
        shared,
        per,
        t::FRAME_VOILUT_SEQUENCE,
        t::VOILUT_FUNCTION,
    )
    .and_then(|o| text(o, t::VOILUT_FUNCTION));
    let function = match voifn.as_deref() {
        Some("LINEAR_EXACT") => VoiFunction::LinearExact,
        Some("SIGMOID") => VoiFunction::Sigmoid,
        _ => VoiFunction::Linear,
    };
    let center_obj = functional(obj, shared, per, t::FRAME_VOILUT_SEQUENCE, t::WINDOW_CENTER);
    let width_obj = functional(obj, shared, per, t::FRAME_VOILUT_SEQUENCE, t::WINDOW_WIDTH);
    let centers = center_obj
        .and_then(|o| o.element(t::WINDOW_CENTER).ok()?.to_multi_float64().ok())
        .unwrap_or_default();
    let widths = width_obj
        .and_then(|o| o.element(t::WINDOW_WIDTH).ok()?.to_multi_float64().ok())
        .unwrap_or_default();
    let names = center_obj.and_then(|o| text(o, t::WINDOW_CENTER_WIDTH_EXPLANATION));
    let mut windows = vec![];
    for (i, (center, width)) in centers.into_iter().zip(widths).enumerate() {
        let (center, width) = (center as f32, width as f32);
        if center.is_finite()
            && width.is_finite()
            && width > 0.0
            && (function != VoiFunction::Linear || width >= 1.0)
        {
            let label = names
                .as_deref()
                .and_then(|s| s.split('\\').nth(i))
                .map(|s| Text::literal(s.to_owned()))
                .unwrap_or_else(|| {
                    Text::pair(
                        format!("DICOM 窗 {}", i + 1),
                        format!("Window preset {}", i + 1),
                    )
                });
            windows.push((
                label,
                Window {
                    center,
                    width,
                    function,
                },
            ));
        }
    }
    let auto = Window {
        center: (range[0] as f64 * 0.5 + range[1] as f64 * 0.5) as f32,
        width: (range[1] - range[0]).max(1.0),
        function: VoiFunction::LinearExact,
    };
    let default_window = windows.first().map(|(_, w)| *w).unwrap_or_else(|| {
        if voi.is_some() {
            Window {
                function: VoiFunction::Lookup,
                ..auto
            }
        } else {
            auto
        }
    });
    windows.push((Text::pair("自动灰阶", "Auto window"), auto));
    if voi.is_some() {
        windows.push((
            Text::literal("DICOM VOI LUT"),
            Window {
                function: VoiFunction::Lookup,
                ..auto
            },
        ));
    }
    if frame.modality.as_ref() == "CT" && units.as_deref() == Some("HU") {
        for (label, center, width) in [
            (Text::pair("软组织", "Soft tissue"), 40.0, 400.0),
            (Text::pair("肺窗", "Lung"), -600.0, 1500.0),
            (Text::pair("骨窗", "Bone"), 400.0, 1800.0),
            (Text::pair("脑窗", "Brain"), 40.0, 80.0),
        ] {
            windows.push((
                label,
                Window {
                    center,
                    width,
                    function: VoiFunction::Linear,
                },
            ));
        }
    }
    Ok(GrayFrame {
        width: w,
        height: h,
        pixels,
        bits: stored,
        signed,
        invert,
        units,
        default_window,
        windows,
        voi,
        range,
    })
}

fn confirmed_classic_hu(
    obj: &DefaultDicomObject,
    frame: &FrameRef,
    slope: f64,
    intercept: f64,
) -> bool {
    frame.modality.as_ref() == "CT"
        && text(obj, t::SOP_CLASS_UID).as_deref() == Some("1.2.840.10008.5.1.4.1.1.2")
        && text(obj, t::IMAGE_TYPE).is_some_and(|v| {
            let fields: Vec<_> = v.split('\\').collect();
            fields.first() == Some(&"ORIGINAL")
                && fields.get(2).is_some_and(|field| *field != "LOCALIZER")
        })
        && text(obj, t::MULTIENERGY_CT_ACQUISITION).is_none_or(|v| v == "NO")
        && slope.is_finite()
        && intercept.is_finite()
        && obj.element(t::RESCALE_SLOPE).is_ok()
        && obj.element(t::RESCALE_INTERCEPT).is_ok()
        && obj.element(t::RESCALE_TYPE).is_err()
}

fn bit_layout(allocated: u16, stored: u16, high: u16) -> Result<(u16, u32)> {
    ensure!(
        matches!(allocated, 1 | 8 | 16)
            && stored > 0
            && stored <= allocated
            && high < allocated
            && high + 1 >= stored,
        Text::pair(
            format!("DICOM 位深不受支持或与 High Bit 不一致（{allocated}/{stored}/{high}）"),
            format!(
                "Unsupported bit depth or inconsistent High Bit (allocated/stored/high: {allocated}/{stored}/{high})"
            )
        )
    );
    Ok((high + 1 - stored, (1u32 << stored) - 1))
}

fn stored_value(raw: u32, stored: u16, shift: u16, mask: u32, signed: bool) -> i32 {
    let value = (raw >> shift) & mask;
    if signed && value & (1 << (stored - 1)) != 0 {
        value as i32 - (1 << stored)
    } else {
        value as i32
    }
}

fn lookup(obj: &InMemDicomObject, signed: bool) -> Result<Lookup> {
    let descriptor = obj.element(t::LUT_DESCRIPTOR)?.to_multi_int::<i32>()?;
    ensure!(
        descriptor.len() == 3,
        Text::pair(
            "DICOM LUT Descriptor 长度无效",
            "Invalid DICOM LUT Descriptor length"
        )
    );
    let (count, first, depth) = (descriptor[0] as u16, descriptor[1] as u16, descriptor[2]);
    let count = if count == 0 {
        65_536
    } else {
        usize::from(count)
    };
    ensure!(
        (8..=16).contains(&depth),
        Text::pair("DICOM LUT 位深无效", "Invalid DICOM lookup table bit depth")
    );
    let data = obj.element(t::LUT_DATA)?;
    let values = match data.value() {
        Value::Primitive(p) => match p {
            dicom_core::PrimitiveValue::U8(bytes)
                if depth == 8 && (count..=count + 1).contains(&bytes.len()) =>
            {
                bytes.iter().copied().take(count).map(u16::from).collect()
            }
            dicom_core::PrimitiveValue::U8(bytes) if bytes.len() == count * 2 => bytes
                .chunks_exact(2)
                .map(|b| u16::from_ne_bytes([b[0], b[1]]))
                .collect(),
            _ => data
                .to_multi_int::<i32>()?
                .into_iter()
                .map(|v| v as u16)
                .collect::<Vec<_>>(),
        },
        _ => bail!(Text::pair("DICOM LUT Data 无效", "Invalid DICOM LUT Data")),
    };
    ensure!(
        values.len() == count,
        Text::pair(
            "DICOM LUT Data 长度不匹配",
            "DICOM LUT Data length differs from the descriptor"
        )
    );
    Ok(Lookup {
        first: if signed {
            i32::from(first as i16)
        } else {
            i32::from(first)
        },
        maximum: ((1u32 << depth) - 1) as f32,
        values,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aligns_and_sign_extends_stored_bits() {
        let (shift, mask) = bit_layout(16, 12, 14).unwrap();
        assert_eq!(
            stored_value(0x8007 | (0x0fff << 3), 12, shift, mask, true),
            -1
        );
        assert_eq!(
            stored_value(0x8007 | (0x0800 << 3), 12, shift, mask, true),
            -2048
        );
        assert_eq!(
            stored_value(0x8007 | (0x07ff << 3), 12, shift, mask, false),
            2047
        );
    }
}
