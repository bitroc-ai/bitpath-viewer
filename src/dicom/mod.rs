use crate::i18n::{Language, Text};
mod compat;
mod pixels;

use anyhow::{Context, Result, bail, ensure};
use dicom_core::{Tag, value::Value};
use dicom_dictionary_std::tags as t;
use dicom_encoding::transfer_syntax::{TransferSyntax, TransferSyntaxIndex};
use dicom_object::{
    DefaultDicomObject, FileMetaTableBuilder, InMemDicomObject, OpenFileOptions, file::ReadPreamble,
};
use dicom_transfer_syntax_registry::TransferSyntaxRegistry;
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs::File,
    io::{BufReader, Cursor, Read, Seek},
    path::{Path, PathBuf},
    sync::Arc,
};

pub use pixels::{Decoder, DisplayFrame, GrayFrame, VoiFunction, Window};

const IMPLICIT_LE: &str = "1.2.840.10008.1.2";
const EXPLICIT_LE: &str = "1.2.840.10008.1.2.1";
const EXPLICIT_BE: &str = "1.2.840.10008.1.2.2";
const MAX_FRAMES: u32 = 100_000;
const MAX_CATALOG_FRAMES: usize = 250_000;

pub fn can_decode(uid: &str) -> bool {
    TransferSyntaxRegistry
        .get(uid)
        .is_some_and(TransferSyntax::can_decode_all)
}

struct HeaderSyntaxes;

impl TransferSyntaxIndex for HeaderSyntaxes {
    fn get(&self, uid: &str) -> Option<&TransferSyntax> {
        // Encapsulated syntaxes usually use Explicit VR LE for the metadata.
        // Preserve the original UID and require a registered decoder for pixels.
        TransferSyntaxRegistry
            .get(uid)
            .or_else(|| TransferSyntaxRegistry.get(EXPLICIT_LE))
    }
}

fn options(
    header_only: bool,
) -> OpenFileOptions<dicom_dictionary_std::StandardDataDictionary, HeaderSyntaxes> {
    let options = OpenFileOptions::new().transfer_syntax_index(HeaderSyntaxes);
    if header_only {
        options.read_until(t::FLOAT_PIXEL_DATA)
    } else {
        options
    }
}

fn open(path: &Path, header_only: bool) -> Result<DefaultDicomObject> {
    let mut input = BufReader::new(File::open(path)?);
    let mut bytes = [0u8; 132];
    let mut len = 0;
    while len < bytes.len() {
        let n = input.read(&mut bytes[len..])?;
        if n == 0 {
            break;
        }
        len += n;
    }
    input.rewind()?;
    let options = options(header_only);
    let part10 = if len >= 132 && &bytes[128..] == b"DICM" {
        Some((ReadPreamble::Always, 128))
    } else if len >= 4 && &bytes[..4] == b"DICM" {
        Some((ReadPreamble::Never, 0))
    } else {
        None
    };
    if let Some((preamble, magic_at)) = part10 {
        // Normalize a recognized malformed header before parsing values. A
        // zeroed VR can otherwise make the parser allocate a huge value.
        if let Some(prefix) = compat::repair_prefix(&mut input, magic_at).context(Text::pair(
            "DICOM 元数据兼容读取失败",
            "Couldn’t recover the legacy DICOM header",
        ))? {
            return Ok(options
                .read_preamble(preamble)
                .from_reader(Cursor::new(prefix).chain(input))?);
        }
        input.rewind()?;
        return Ok(options.read_preamble(preamble).from_reader(input)?);
    }
    if len >= 8 && bytes[..2] == [2, 0] {
        return Ok(options
            .read_preamble(ReadPreamble::Never)
            .from_reader(Cursor::new(b"DICM").chain(input))?);
    }
    ensure!(
        len >= 8,
        Text::pair(
            "文件太短，无法读取 DICOM 文件头",
            "File is too short to contain a DICOM header"
        )
    );
    let vr = matches!(
        &bytes[4..6],
        b"AE"
            | b"AS"
            | b"AT"
            | b"CS"
            | b"DA"
            | b"DS"
            | b"DT"
            | b"FD"
            | b"FL"
            | b"IS"
            | b"LO"
            | b"LT"
            | b"OB"
            | b"OD"
            | b"OF"
            | b"OL"
            | b"OV"
            | b"OW"
            | b"PN"
            | b"SH"
            | b"SL"
            | b"SQ"
            | b"SS"
            | b"ST"
            | b"SV"
            | b"TM"
            | b"UC"
            | b"UI"
            | b"UL"
            | b"UN"
            | b"UR"
            | b"US"
            | b"UT"
            | b"UV"
    );
    let syntax = match (bytes[0], bytes[1], vr) {
        (0x00..=0x28, 0, true) => EXPLICIT_LE,
        (0, 0x08..=0x28, true) => EXPLICIT_BE,
        (0x00..=0x28, 0, false) => IMPLICIT_LE,
        _ => bail!(Text::pair(
            "文件头无法识别为 DICOM",
            "Unrecognized DICOM header"
        )),
    };
    // A dataset without file meta has no transfer syntax UID. Recognize the
    // standard uncompressed encodings by its initial tag and VR.
    let meta = FileMetaTableBuilder::new()
        .transfer_syntax(syntax)
        .media_storage_sop_class_uid("2.25.0")
        .media_storage_sop_instance_uid("2.25.0")
        .build()?;
    let mut prefix = b"DICM".to_vec();
    meta.write(&mut prefix)?;
    Ok(options
        .read_preamble(ReadPreamble::Never)
        .from_reader(Cursor::new(prefix).chain(input))?)
}

#[derive(Clone, Copy, Debug)]
pub struct Geometry {
    pub row: [f64; 3],
    pub col: [f64; 3],
    pub position: [f64; 3],
}

#[derive(Clone, Debug)]
pub struct FrameRef {
    pub(super) path: Arc<PathBuf>,
    pub frame: u32,
    pub size: [u32; 2],
    pub syntax: Arc<str>,
    modality: Arc<str>,
    instance: Option<i32>,
    stack_position: Option<i32>,
    dimensions: Vec<i32>,
    pub geometry: Option<Geometry>,
    pub patient_spacing: Option<[f64; 2]>,
    pub reference: Option<Arc<str>>,
    pub acquisition_time: Option<f64>,
    pub spacing: Option<[f64; 2]>,
    pub orientation: Option<[String; 4]>,
}

#[derive(Debug)]
pub struct Stack {
    pub is_reference: bool,
    pub phase: Option<i32>,
    pub contrasts: Vec<(Text, String)>,
    pub label: Text,
    pub frames: Vec<FrameRef>,
    pub sort: Text,
}

impl Stack {
    pub fn is_spatial(&self) -> bool {
        if self.is_reference {
            return false;
        }
        if let Some(first) = self.frames.first().and_then(|f| f.geometry) {
            if self.frames.iter().any(|f| {
                f.geometry.is_some_and(|g| {
                    g.position
                        .iter()
                        .zip(first.position)
                        .any(|(a, b)| (a - b).abs() > 1e-4)
                })
            }) {
                return true;
            }
            if self.frames.iter().all(|f| f.geometry.is_some()) {
                return false;
            }
        }
        self.frames
            .first()
            .is_some_and(|f| matches!(f.modality.as_ref(), "CT" | "MR" | "PT"))
    }
}

#[derive(Debug)]
pub struct Series {
    pub number: Option<i32>,
    pub label: Text,
    pub uid: String,
    pub modality: Arc<str>,
    pub stacks: Vec<Stack>,
    pub syntaxes: BTreeSet<Arc<str>>,
}

#[derive(Debug)]
pub struct Study {
    pub label: Text,
    pub uid: String,
    pub series: Vec<Series>,
}

#[derive(Debug)]
pub struct Catalog {
    pub studies: Vec<Study>,
    pub skipped: usize,
    pub warnings: Vec<Text>,
}

struct Header {
    series_number: Option<i32>,
    study: String,
    study_name: Text,
    series: String,
    series_name: Text,
    instance_uid: String,
    modality: Arc<str>,
    groups: Groups,
}

pub fn catalog(path: &Path, cancelled: impl Fn() -> bool) -> Result<Catalog> {
    let mut studies: BTreeMap<String, StudyBuilder> = BTreeMap::new();
    let mut seen = HashSet::new();
    let mut skipped = 0;
    let mut warnings = Vec::new();
    let mut files = 0;
    let mut frames = 0;
    let single = !path.is_dir();
    let entries = walkdir::WalkDir::new(path)
        .follow_links(true)
        .sort_by_file_name()
        .into_iter()
        .filter_map(|entry| match entry {
            Ok(entry) if entry.file_type().is_file() => Some(Ok(entry.into_path())),
            Ok(_) => None,
            Err(error) => Some(Err(anyhow::Error::from(error))),
        });
    for entry in entries {
        ensure!(!cancelled(), Text::pair("读取已取消", "Read canceled"));
        let candidate = match entry {
            Ok(candidate) => candidate,
            Err(error) => {
                skipped += 1;
                if warnings.len() < 8 {
                    warnings.push(Text::compose(|lang| lang.diagnostic(&error)));
                }
                continue;
            }
        };
        files += 1;
        ensure!(
            files <= 250_000,
            Text::pair(
                "目录文件数量超出扫描预算",
                "Folder exceeds the file scan limit"
            )
        );
        match read_header(&candidate) {
            Ok(header) => {
                if !header.instance_uid.is_empty() && !seen.insert(header.instance_uid.clone()) {
                    continue;
                }
                frames += header.groups.values().map(Vec::len).sum::<usize>();
                ensure!(
                    frames <= MAX_CATALOG_FRAMES,
                    Text::pair(
                        "检查帧数超出目录索引预算",
                        "Study exceeds the frame indexing limit"
                    )
                );
                let study = studies.entry(header.study).or_insert_with(|| StudyBuilder {
                    label: header.study_name,
                    series: BTreeMap::new(),
                });
                let series = study
                    .series
                    .entry(header.series)
                    .or_insert_with(|| SeriesBuilder {
                        number: header.series_number,
                        label: header.series_name,
                        modality: header.modality,
                        groups: BTreeMap::new(),
                    });
                for (key, refs) in header.groups {
                    series.groups.entry(key).or_default().extend(refs);
                }
            }
            Err(error) if single => {
                return Err(error).context(Text::pair(
                    "无法打开 DICOM 影像",
                    "Couldn’t open DICOM image",
                ));
            }
            Err(error) => {
                skipped += 1;
                let hint = candidate
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if warnings.len() < 8
                    && (matches!(hint.as_str(), "dcm" | "dicom" | "ima")
                        || error.to_string().contains("DICOM 图像"))
                {
                    let file = candidate.file_name().unwrap_or_default().to_string_lossy();
                    warnings.push(Text::compose(|lang| {
                        format!("{file}: {}", lang.diagnostic(&error))
                    }));
                }
            }
        }
    }
    ensure!(
        !studies.is_empty(),
        Text::compose(|lang| {
            let details = warnings
                .first()
                .map_or(String::new(), |s| format!(": {}", s.get(lang)));
            match lang {
                Language::Chinese => {
                    format!("目录未找到可列出的 DICOM 图像（检查 {files} 个文件）{details}")
                }
                Language::English => {
                    format!("No DICOM images found. Files scanned: {files}{details}")
                }
            }
        })
    );
    let studies = studies
        .into_iter()
        .map(|(uid, study)| Study {
            label: study.label,
            uid,
            series: study
                .series
                .into_iter()
                .map(|(uid, series)| series.finish(uid))
                .collect(),
        })
        .collect();
    Ok(Catalog {
        studies,
        skipped,
        warnings,
    })
}

type Groups = BTreeMap<(bool, Vec<(Text, String)>), Vec<FrameRef>>;

struct StudyBuilder {
    label: Text,
    series: BTreeMap<String, SeriesBuilder>,
}

struct SeriesBuilder {
    number: Option<i32>,
    label: Text,
    modality: Arc<str>,
    groups: Groups,
}

impl SeriesBuilder {
    fn finish(self, uid: String) -> Series {
        let mut syntaxes = BTreeSet::new();
        let has_references = self.groups.keys().any(|(reference, _)| *reference);
        let stacks = self
            .groups
            .into_iter()
            .map(|((is_reference, key), mut frames)| {
                syntaxes.extend(frames.iter().map(|frame| frame.syntax.clone()));
                let sort = sort_stack(&mut frames);
                let label = if is_reference {
                    Text::pair("参考图", "Reference images")
                } else if has_references && key.is_empty() {
                    Text::pair(
                        format!("{} 切片", self.modality),
                        format!("{} slices", self.modality),
                    )
                } else if key.is_empty() {
                    Text::pair("原始采集", "Original acquisition")
                } else {
                    Text::compose(|lang| {
                        key.iter()
                            .map(|(name, value)| format!("{} {value}", name.get(lang)))
                            .collect::<Vec<_>>()
                            .join(" · ")
                    })
                };
                let (phase, contrasts): (Vec<_>, Vec<_>) =
                    key.into_iter().partition(|(k, _)| k == &phase_label());
                Stack {
                    is_reference,
                    phase: phase.first().and_then(|(_, value)| value.parse().ok()),
                    contrasts,
                    label,
                    frames,
                    sort,
                }
            })
            .collect();
        Series {
            number: self.number,
            label: self.label,
            uid,
            modality: self.modality,
            stacks,
            syntaxes,
        }
    }
}

fn read_header(path: &Path) -> Result<Header> {
    let obj = open(path, true)?;
    let size = [t::COLUMNS, t::ROWS].map(|tag| integer(&obj, tag).unwrap_or(0));
    ensure!(
        size.iter().all(|&n| n > 0),
        Text::pair(
            "DICOM 对象缺少二维图像尺寸",
            "DICOM object has no valid image dimensions"
        )
    );
    let study = text(&obj, t::STUDY_INSTANCE_UID).context(Text::pair(
        "DICOM 图像缺少 Study Instance UID",
        "DICOM image is missing its Study Instance UID",
    ))?;
    let series = text(&obj, t::SERIES_INSTANCE_UID).context(Text::pair(
        "DICOM 图像缺少 Series Instance UID",
        "DICOM image is missing its Series Instance UID",
    ))?;
    let instance_uid = text(&obj, t::SOP_INSTANCE_UID).unwrap_or_default();
    let study_name = text(&obj, t::STUDY_DESCRIPTION)
        .or_else(|| text(&obj, t::STUDY_DATE))
        .map(Text::literal)
        .unwrap_or_else(|| Text::pair("检查", "Study"));
    let series_name = text(&obj, t::SERIES_DESCRIPTION)
        .or_else(|| text(&obj, t::PROTOCOL_NAME))
        .map(Text::literal)
        .unwrap_or_else(|| Text::pair("序列", "Series"));
    let modality = Arc::<str>::from(text(&obj, t::MODALITY).unwrap_or_else(|| "DICOM".to_owned()));
    let syntax = Arc::<str>::from(obj.meta().transfer_syntax().trim_end_matches(['\0', ' ']));
    let instance = integer(&obj, t::INSTANCE_NUMBER);
    let count = integer(&obj, t::NUMBER_OF_FRAMES).unwrap_or(1);
    ensure!(
        count > 0 && count as u32 <= MAX_FRAMES,
        Text::pair(
            "DICOM 图像帧数超出索引预算",
            "DICOM image exceeds the frame indexing limit"
        )
    );
    let per_frames = items(&obj, t::PER_FRAME_FUNCTIONAL_GROUPS_SEQUENCE);
    let shared = first(&obj, t::SHARED_FUNCTIONAL_GROUPS_SEQUENCE);
    let pointers: Vec<_> = items(&obj, t::DIMENSION_INDEX_SEQUENCE)
        .iter()
        .map(|item| {
            item.element(t::DIMENSION_INDEX_POINTER)
                .ok()
                .and_then(|el| el.value().to_tag().ok())
        })
        .collect();
    let path = Arc::new(path.to_owned());
    let reference = text(&obj, t::FRAME_OF_REFERENCE_UID)
        .filter(|s| !s.is_empty())
        .map(Arc::<str>::from);
    let acquisition_time = text(&obj, t::ACQUISITION_TIME).and_then(|s| {
        let h: u8 = s.get(0..2)?.parse().ok()?;
        let m: u8 = s.get(2..4)?.parse().ok()?;
        let seconds: f64 = s.get(4..)?.parse().ok()?;
        (h < 24 && m < 60 && (0.0..61.0).contains(&seconds))
            .then_some(f64::from(h) * 3600.0 + f64::from(m) * 60.0 + seconds)
    });
    use dicom_dictionary_std::uids::*;
    let sop = text(&obj, t::SOP_CLASS_UID);
    let capture = matches!(
        sop.as_deref()
            .unwrap_or(obj.meta().media_storage_sop_class_uid()),
        SECONDARY_CAPTURE_IMAGE_STORAGE
            | MULTI_FRAME_SINGLE_BIT_SECONDARY_CAPTURE_IMAGE_STORAGE
            | MULTI_FRAME_GRAYSCALE_BYTE_SECONDARY_CAPTURE_IMAGE_STORAGE
            | MULTI_FRAME_GRAYSCALE_WORD_SECONDARY_CAPTURE_IMAGE_STORAGE
            | MULTI_FRAME_TRUE_COLOR_SECONDARY_CAPTURE_IMAGE_STORAGE
    );
    let color = integer(&obj, t::SAMPLES_PER_PIXEL).is_some_and(|n| n > 1)
        || text(&obj, t::PHOTOMETRIC_INTERPRETATION)
            .is_some_and(|pi| !matches!(pi.as_str(), "MONOCHROME1" | "MONOCHROME2"));
    let mut groups: Groups = BTreeMap::new();
    for frame in 0..count as u32 {
        let per = per_frames.get(frame as usize);
        let contents = per.and_then(|per| first(per, t::FRAME_CONTENT_SEQUENCE));
        let dimensions = contents
            .and_then(|c| {
                c.element(t::DIMENSION_INDEX_VALUES)
                    .ok()?
                    .to_multi_int()
                    .ok()
            })
            .unwrap_or_default();
        let geometry = geometry(&obj, shared, per);
        let patient_spacing = functional(
            &obj,
            shared,
            per,
            t::PIXEL_MEASURES_SEQUENCE,
            t::PIXEL_SPACING,
        )
        .and_then(|obj| numbers::<2>(obj, t::PIXEL_SPACING))
        .filter(|v| v.iter().all(|n| *n > 0.0));
        let spacing = patient_spacing
            .or_else(|| numbers::<2>(&obj, t::IMAGER_PIXEL_SPACING))
            .or_else(|| numbers::<2>(&obj, t::PIXEL_ASPECT_RATIO))
            .filter(|v| v.iter().all(|n| *n > 0.0));
        let is_reference = color || (capture && geometry.is_none());
        let selectors = if is_reference {
            Vec::new()
        } else {
            frame_selectors(&obj, shared, per, contents, &pointers, &dimensions)
        };
        groups
            .entry((is_reference, selectors))
            .or_default()
            .push(FrameRef {
                path: path.clone(),
                frame,
                syntax: syntax.clone(),
                modality: modality.clone(),
                instance,
                stack_position: contents.and_then(|c| integer(c, t::IN_STACK_POSITION_NUMBER)),
                dimensions,
                geometry,
                size: size.map(|n| n as u32),
                reference: reference.clone(),
                acquisition_time,
                patient_spacing,
                spacing,
                orientation: None,
            });
    }
    Ok(Header {
        series_number: integer(&obj, t::SERIES_NUMBER),
        study,
        study_name,
        series,
        series_name,
        instance_uid,
        modality,
        groups,
    })
}

fn phase_label() -> Text {
    Text::pair("时相", "Phase")
}

fn frame_selectors(
    root: &InMemDicomObject,
    shared: Option<&InMemDicomObject>,
    per: Option<&InMemDicomObject>,
    contents: Option<&InMemDicomObject>,
    pointers: &[Option<Tag>],
    dimensions: &[i32],
) -> Vec<(Text, String)> {
    let echo = functional(
        root,
        shared,
        per,
        t::MR_ECHO_SEQUENCE,
        t::EFFECTIVE_ECHO_TIME,
    )
    .and_then(|o| text(o, t::EFFECTIVE_ECHO_TIME))
    .or_else(|| text(root, t::ECHO_NUMBERS))
    .or_else(|| text(root, t::ECHO_TIME));
    let time = contents
        .and_then(|o| text(o, t::TEMPORAL_POSITION_INDEX))
        .or_else(|| text(root, t::TEMPORAL_POSITION_IDENTIFIER));
    let diffusion = functional(
        root,
        shared,
        per,
        t::MR_DIFFUSION_SEQUENCE,
        t::DIFFUSION_B_VALUE,
    )
    .and_then(|o| text(o, t::DIFFUSION_B_VALUE));
    let gradient = per
        .and_then(|o| first(o, t::MR_DIFFUSION_SEQUENCE))
        .or_else(|| shared.and_then(|o| first(o, t::MR_DIFFUSION_SEQUENCE)))
        .and_then(|o| first(o, t::DIFFUSION_GRADIENT_DIRECTION_SEQUENCE))
        .and_then(|o| numbers::<3>(o, t::DIFFUSION_GRADIENT_ORIENTATION))
        .map(|g| format!("{:.5}/{:.5}/{:.5}", g[0], g[1], g[2]));
    let mut result: Vec<_> = [
        (phase_label(), time),
        (Text::pair("回波", "Echo"), echo),
        (Text::literal("b"), diffusion),
        (Text::pair("扩散方向", "Diffusion direction"), gradient),
        (
            Text::pair("堆栈", "Stack"),
            contents.and_then(|o| text(o, t::STACK_ID)),
        ),
    ]
    .into_iter()
    .filter_map(|(label, value)| value.map(|v| (label, v)))
    .collect();
    for (i, (pointer, value)) in pointers.iter().zip(dimensions).enumerate() {
        if let Some(tag) = pointer
            && !matches!(
                *tag,
                t::IMAGE_POSITION_PATIENT
                    | t::IMAGE_ORIENTATION_PATIENT
                    | t::IN_STACK_POSITION_NUMBER
                    | t::SLICE_LOCATION
                    | t::TEMPORAL_POSITION_INDEX
                    | t::EFFECTIVE_ECHO_TIME
                    | t::STACK_ID
            )
        {
            result.push((
                Text::pair(
                    format!("维度 {} {}", i + 1, tag),
                    format!("Dimension {} {}", i + 1, tag),
                ),
                value.to_string(),
            ));
        }
    }
    result
}

fn geometry(
    root: &InMemDicomObject,
    shared: Option<&InMemDicomObject>,
    per: Option<&InMemDicomObject>,
) -> Option<Geometry> {
    if text(root, t::ANATOMICAL_ORIENTATION_TYPE).is_some_and(|value| value != "BIPED") {
        return None;
    }
    let orientations = functional(
        root,
        shared,
        per,
        t::PLANE_ORIENTATION_SEQUENCE,
        t::IMAGE_ORIENTATION_PATIENT,
    )?;
    let v = numbers::<6>(orientations, t::IMAGE_ORIENTATION_PATIENT)?;
    let positions = functional(
        root,
        shared,
        per,
        t::PLANE_POSITION_SEQUENCE,
        t::IMAGE_POSITION_PATIENT,
    )?;
    let position = numbers::<3>(positions, t::IMAGE_POSITION_PATIENT)?;
    let row = [v[0], v[1], v[2]];
    let col = [v[3], v[4], v[5]];
    let valid = |a| (dot(a, a) - 1.0).abs() < 0.002;
    (valid(row) && valid(col) && dot(row, col).abs() < 0.002).then_some(Geometry {
        row,
        col,
        position,
    })
}

fn sort_stack(frames: &mut [FrameRef]) -> Text {
    let baseline = frames.first().and_then(|f| f.geometry);
    let consistent = baseline.filter(|g| {
        frames.iter().all(|f| {
            f.geometry.is_some_and(|other| {
                dot(g.row, other.row) > 0.9998 && dot(g.col, other.col) > 0.9998
            })
        })
    });
    let fallback = |a: &FrameRef, b: &FrameRef| {
        a.stack_position
            .cmp(&b.stack_position)
            .then_with(|| a.instance.cmp(&b.instance))
            .then_with(|| a.dimensions.cmp(&b.dimensions))
            .then_with(|| a.path.cmp(&b.path))
            .then_with(|| a.frame.cmp(&b.frame))
    };
    if let Some(geometry) = consistent {
        let [a, b, c] = geometry.row;
        let [d, e, f] = geometry.col;
        let normal = [b * f - c * e, c * d - a * f, a * e - b * d];
        let projection = |frame: &FrameRef| dot(normal, frame.geometry.unwrap().position);
        frames.sort_by(|a, b| {
            projection(a)
                .total_cmp(&projection(b))
                .then_with(|| fallback(a, b))
        });
        for frame in frames.iter_mut() {
            if let Some(g) = frame.geometry {
                frame.orientation = Some([
                    direction(g.row, -1.0),
                    direction(g.row, 1.0),
                    direction(g.col, -1.0),
                    direction(g.col, 1.0),
                ]);
            }
        }
        if frames
            .windows(2)
            .any(|w| (projection(&w[0]) - projection(&w[1])).abs() < 0.001)
        {
            return Text::pair(
                "空间投影，同位置保留全部帧",
                "Patient position (includes frames at the same location)",
            );
        }
        Text::pair("空间投影（患者坐标）", "Patient position")
    } else {
        frames.sort_by(fallback);
        Text::pair(
            "几何不完整或方向不一致，按堆栈位置、实例号和帧顺序浏览",
            "Inconsistent or missing geometry. Sorted by stack position, instance number, then frame number.",
        )
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}

fn direction(axis: [f64; 3], sign: f64) -> String {
    let mut values: Vec<_> = axis
        .into_iter()
        .zip([('R', 'L'), ('A', 'P'), ('F', 'H')])
        .filter(|(strength, _)| strength.abs() > 0.05)
        .map(|(strength, (neg, pos))| {
            (
                strength.abs(),
                if strength * sign < 0.0 { neg } else { pos },
            )
        })
        .collect();
    values.sort_by(|a, b| b.0.total_cmp(&a.0));
    values.into_iter().map(|(_, label)| label).collect()
}

fn items(obj: &InMemDicomObject, tag: Tag) -> &[InMemDicomObject] {
    obj.element(tag)
        .ok()
        .and_then(|el| el.items())
        .unwrap_or_default()
}

fn first(obj: &InMemDicomObject, tag: Tag) -> Option<&InMemDicomObject> {
    items(obj, tag).first()
}

fn text(obj: &InMemDicomObject, tag: Tag) -> Option<String> {
    let value = obj.element(tag).ok()?.to_str().ok()?;
    let value = value.trim_matches([' ', '\0']);
    (!value.is_empty()).then(|| value.to_owned())
}

fn integer(obj: &InMemDicomObject, tag: Tag) -> Option<i32> {
    obj.element(tag).ok()?.to_int().ok()
}

fn numbers<const N: usize>(obj: &InMemDicomObject, tag: Tag) -> Option<[f64; N]> {
    let values: [f64; N] = obj
        .element(tag)
        .ok()?
        .to_multi_float64()
        .ok()?
        .try_into()
        .ok()?;
    values.iter().all(|n| n.is_finite()).then_some(values)
}

fn functional<'a>(
    root: &'a InMemDicomObject,
    shared: Option<&'a InMemDicomObject>,
    per: Option<&'a InMemDicomObject>,
    sequence: Tag,
    field: Tag,
) -> Option<&'a InMemDicomObject> {
    [
        per.and_then(|o| first(o, sequence)),
        shared.and_then(|o| first(o, sequence)),
        Some(root),
    ]
    .into_iter()
    .flatten()
    .find(|o| o.element(field).is_ok())
}
