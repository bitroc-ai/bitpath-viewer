use crate::i18n::Text;
use exif::{In, Tag};
use png::{ColorType, Info, Unit};

#[derive(Default)]
pub(super) struct Metadata(pub Vec<(&'static str, &'static str, Text)>);

impl Metadata {
    pub fn add(&mut self, zh: &'static str, en: &'static str, value: impl ToString) {
        self.0.push((zh, en, Text::literal(value.to_string())));
    }

    pub fn png(&mut self, info: &Info<'_>) {
        let (zh, en) = match info.color_type {
            ColorType::Indexed => ("调色板索引", "Indexed"),
            ColorType::Grayscale => ("灰度", "Grayscale"),
            ColorType::GrayscaleAlpha => ("灰度 + Alpha", "Grayscale + alpha"),
            ColorType::Rgb => ("RGB", "RGB"),
            ColorType::Rgba => ("RGBA", "RGBA"),
        };
        self.0.push(("像素类型", "Pixel type", Text::pair(zh, en)));
        self.add(
            "样本位深",
            "Sample depth",
            format!("{} bit", info.bit_depth as u8),
        );
        if let Some(palette) = &info.palette {
            self.add("调色板条目", "Palette entries", palette.len() / 3);
        }
        if info.trns.is_some() {
            self.add("透明信息", "Transparency", "tRNS");
        }
        if info.srgb.is_some() {
            self.add("色彩空间", "Color space", "sRGB");
        }
        if let Some(d) = info.pixel_dims {
            if d.unit == Unit::Meter {
                self.add(
                    "像素密度",
                    "Pixel density",
                    format!("{} × {} px/m", d.xppu, d.yppu),
                );
            } else {
                self.add(
                    "像素密度比",
                    "Pixel density ratio",
                    format!("{} ∶ {}", d.xppu, d.yppu),
                );
            }
        }
    }

    pub fn exif(&mut self, bytes: Vec<u8>) {
        let Ok(exif) = exif::Reader::new().read_raw(bytes) else {
            return;
        };
        for (tag, zh, en) in [
            (Tag::Make, "设备厂商", "Make"),
            (Tag::Model, "设备型号", "Model"),
            (Tag::DateTimeOriginal, "拍摄时间", "Date taken"),
            (Tag::Orientation, "EXIF 方向", "EXIF orientation"),
            (Tag::ExposureTime, "曝光时间", "Exposure"),
            (Tag::FNumber, "光圈", "Aperture"),
            (Tag::PhotographicSensitivity, "感光度", "ISO"),
            (Tag::FocalLength, "焦距", "Focal length"),
            (Tag::Software, "软件", "Software"),
        ] {
            if let Some(field) = exif.get_field(tag, In::PRIMARY) {
                self.add(zh, en, field.display_value().with_unit(&exif));
            }
        }
    }
}
