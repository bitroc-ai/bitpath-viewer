use crate::i18n::Text;
use crate::{dicom, raster, wsi};
use anyhow::{Context, Result, bail};
use eframe::egui;
use image::RgbaImage;
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, mpsc},
    thread,
};

pub const WSI_EXTENSIONS: &[&str] = &[
    "svs", "ndpi", "scn", "bif", "mrxs", "vms", "vmu", "tif", "tiff", "kfb", "sxs",
];
const FRAME_BUDGET: usize = 128 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub study: usize,
    pub series: usize,
    pub stack: usize,
}

impl Selection {
    pub fn stack(self, catalog: &dicom::Catalog) -> &dicom::Stack {
        &catalog.studies[self.study].series[self.series].stacks[self.stack]
    }
}

pub enum Plan {
    RasterDetail(raster::Key),
    RasterTiles(raster::TileRequest),
    Tiles(Vec<wsi::Tile>),
    Frame {
        selection: Selection,
        index: usize,
        first_available: bool,
    },
    Associated(String),
    Idle,
}

enum Document {
    Raster(raster::Source),
    Slide(wsi::Slide),
    Exam(Arc<dicom::Catalog>),
}

fn open_document(path: &Path, cancelled: impl Fn() -> bool) -> Result<Document> {
    let metadata = path.metadata().with_context(|| {
        Text::pair(
            format!("无法访问 {}", path.display()),
            format!("Couldn’t access {}", path.display()),
        )
    })?;
    if metadata.is_dir() {
        return Ok(Document::Exam(Arc::new(dicom::catalog(path, cancelled)?)));
    }
    if !metadata.is_file() {
        bail!(Text::pair(
            "请选择影像文件或 DICOM 检查目录",
            "Choose an image file or a DICOM study folder"
        ));
    }
    if let Some(slide) = wsi::Slide::probe(path)? {
        return Ok(Document::Slide(slide));
    }
    if let Some(image) = raster::probe(path)? {
        return Ok(Document::Raster(image));
    }
    dicom::catalog(path, cancelled)
        .map(|exam| Document::Exam(Arc::new(exam)))
        .with_context(|| {
            let hint = path
                .extension()
                .and_then(|ext| ext.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            if matches!(hint.as_str(), "mrxs" | "vms" | "vmu") {
                Text::pair("切片格式未识别，请检查入口文件及同目录配套数据", "Unrecognized slide format. Check that the main slide file and its companion files are in the same folder")
            } else {
                Text::pair("影像文件无法读取", "Couldn’t read the image file")
            }
        })
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Ticket {
    pub source: u64,
    pub view: u64,
}

pub enum Event {
    Raster(raster::Raster),
    RasterRows(raster::Strip, raster::Budget),
    RasterTiles(raster::TileBatch),
    Slide(wsi::Info),
    Exam(Arc<dicom::Catalog>),
    Preview(Result<RgbaImage>),
    Tile(wsi::Tile, Result<RgbaImage>),
    Frame {
        selection: Selection,
        index: usize,
        data: dicom::DisplayFrame,
    },
    Associated(String, RgbaImage),
    /// Small preview of an associated image (label, macro, thumbnail) for the info panel.
    Thumbnail(String, RgbaImage),
    FrameFailure {
        selection: Selection,
        index: usize,
        error: anyhow::Error,
    },
    Failure(anyhow::Error),
}

struct Pending {
    ticket: Ticket,
    path: Option<PathBuf>,
    plan: Option<Plan>,
    stopped: bool,
}

struct Inbox {
    latest: Mutex<Pending>,
    ready: Condvar,
}

pub struct Worker {
    inbox: Arc<Inbox>,
    pub events: mpsc::Receiver<(Ticket, Event)>,
}

impl Worker {
    pub fn new(ctx: egui::Context) -> Self {
        let inbox = Arc::new(Inbox {
            latest: Mutex::new(Pending {
                ticket: Ticket::default(),
                path: None,
                plan: None,
                stopped: false,
            }),
            ready: Condvar::new(),
        });
        let (sender, events) = mpsc::sync_channel(8);
        let queue = inbox.clone();
        thread::spawn(move || run(&queue, &sender, &ctx));
        Self { inbox, events }
    }

    pub fn set_source(&self, path: Option<PathBuf>) -> Ticket {
        let mut pending = self.inbox.latest.lock().unwrap();
        pending.ticket.source += 1;
        pending.ticket.view = 0;
        pending.path = path;
        pending.plan = None;
        self.inbox.ready.notify_one();
        pending.ticket
    }

    pub fn plan(&self, plan: Plan) -> Ticket {
        let mut pending = self.inbox.latest.lock().unwrap();
        pending.ticket.view += 1;
        pending.plan = Some(plan);
        self.inbox.ready.notify_one();
        pending.ticket
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.inbox.latest.lock().unwrap().stopped = true;
        self.inbox.ready.notify_one();
    }
}

fn run(inbox: &Inbox, tx: &mpsc::SyncSender<(Ticket, Event)>, ctx: &egui::Context) {
    let mut current_source = 0;
    let mut doc = None;
    let mut frames = FrameCache::default();
    let mut previews = raster::Cache::default();
    loop {
        let (ticket, path, plan) = {
            let pending = inbox.latest.lock().unwrap();
            let mut pending = inbox
                .ready
                .wait_while(pending, |p| {
                    p.ticket.source == current_source && p.plan.is_none() && !p.stopped
                })
                .unwrap();
            if pending.stopped {
                break;
            }
            (pending.ticket, pending.path.take(), pending.plan.take())
        };
        let cancelled = |view: bool| {
            let active = inbox.latest.lock().unwrap();
            active.stopped
                || active.ticket.source != ticket.source
                || (view && active.ticket.view != ticket.view)
        };
        let send = |event, view| {
            if !cancelled(view) {
                // Wake the UI before attempting to enqueue behind a full buffer.
                ctx.request_repaint();
                if tx.send((ticket, event)).is_ok() {
                    ctx.request_repaint();
                }
            }
        };
        if ticket.source != current_source {
            current_source = ticket.source;
            doc = None;
            frames = FrameCache::default();
        }
        if let Some(path) = path {
            match open_document(&path, || cancelled(false)) {
                Ok(Document::Slide(mut slide)) => {
                    send(Event::Slide(slide.info.clone()), false);
                    let preview = slide.preview(|| cancelled(false));
                    send(Event::Preview(preview), false);
                    for name in slide.info.associated.clone() {
                        if cancelled(false) {
                            break;
                        }
                        if let Ok(image) = slide.associated(&name) {
                            let thumb = image::DynamicImage::ImageRgba8(image)
                                .thumbnail(320, 240)
                                .into_rgba8();
                            send(Event::Thumbnail(name, thumb), false);
                        }
                    }
                    doc = Some(Document::Slide(slide));
                }
                Ok(Document::Raster(source)) => {
                    let budget = raster::Budget::for_window(ctx);
                    let result =
                        source.load(budget, &mut previews, &|| cancelled(false), |strip| {
                            send(Event::RasterRows(strip, budget), false)
                        });
                    send(result.map_or_else(Event::Failure, Event::Raster), false);
                }
                Ok(Document::Exam(exam)) => {
                    send(Event::Exam(exam.clone()), false);
                    doc = Some(Document::Exam(exam));
                }
                Err(error) => send(Event::Failure(error), false),
            }
        }
        if cancelled(true) {
            continue;
        }
        match (doc.as_mut(), plan) {
            (_, Some(Plan::RasterDetail(key))) => {
                let result = key.detail(&|| cancelled(true));
                send(result.map_or_else(Event::Failure, Event::Raster), true);
            }
            (_, Some(Plan::RasterTiles(request))) => {
                let result = request.prepare(|| cancelled(true));
                send(result.map_or_else(Event::Failure, Event::RasterTiles), true);
            }
            (Some(Document::Slide(slide)), Some(Plan::Tiles(tiles))) => {
                for tile in tiles {
                    if cancelled(true) {
                        break;
                    }
                    send(Event::Tile(tile, slide.tile(tile)), true);
                }
            }
            (Some(Document::Slide(slide)), Some(Plan::Associated(name))) => {
                match slide.associated(&name) {
                    Ok(img) => send(Event::Associated(name, img), true),
                    Err(error) => send(Event::Failure(error), true),
                }
            }
            (
                Some(Document::Exam(exam)),
                Some(Plan::Frame {
                    selection,
                    index,
                    first_available,
                }),
            ) => {
                if frames.selection != Some(selection) {
                    frames = FrameCache {
                        selection: Some(selection),
                        ..FrameCache::default()
                    };
                }
                let stack = selection.stack(exam);
                let mut error = None;
                let mut shown = None;
                let stop = if first_available {
                    stack.frames.len()
                } else {
                    index + 1
                };
                let mut unsupported = std::collections::HashSet::new();
                for i in index..stop {
                    if cancelled(true) {
                        break;
                    }
                    let reference = &stack.frames[i];
                    if unsupported.contains(&reference.syntax) {
                        continue;
                    }
                    match frames.get(i, reference) {
                        Ok(data) => {
                            send(
                                Event::Frame {
                                    selection,
                                    index: i,
                                    data,
                                },
                                true,
                            );
                            shown = Some(i);
                            break;
                        }
                        Err(err) => {
                            if !dicom::can_decode(&reference.syntax) {
                                unsupported.insert(reference.syntax.clone());
                            }
                            let name = reference
                                .path
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy();
                            let number = i + 1;
                            let context = if stack.is_reference {
                                Text::pair(
                                    format!("参考图 {number}（{name}）"),
                                    format!("Reference image {number} ({name})"),
                                )
                            } else {
                                Text::pair(
                                    format!("图像 {number}（{name}）"),
                                    format!("Image {number} ({name})"),
                                )
                            };
                            error.get_or_insert((i, err.context(context)));
                        }
                    }
                }
                if let Some(index) = shown {
                    for neighbor in [index.checked_add(1), index.checked_sub(1)]
                        .into_iter()
                        .flatten()
                    {
                        if cancelled(true) {
                            break;
                        }
                        if let Some(frame) = stack.frames.get(neighbor) {
                            let _ = frames.get(neighbor, frame);
                        }
                    }
                } else if let Some((index, error)) = error {
                    send(
                        Event::FrameFailure {
                            selection,
                            index,
                            error,
                        },
                        true,
                    );
                }
            }
            _ => {}
        }
    }
}

#[derive(Default)]
struct FrameCache {
    selection: Option<Selection>,
    decoder: dicom::Decoder,
    entries: VecDeque<(usize, dicom::DisplayFrame)>,
    bytes: usize,
}

impl FrameCache {
    fn get(&mut self, i: usize, frame: &dicom::FrameRef) -> Result<dicom::DisplayFrame> {
        if let Some(index) = self.entries.iter().position(|(key, _)| *key == i) {
            let entry = self.entries.remove(index).unwrap();
            let value = entry.1.clone();
            self.entries.push_back(entry);
            return Ok(value);
        }
        let value = self.decoder.display(frame)?;
        let size = value.byte_len();
        while self.entries.len() >= 5 || self.bytes + size > FRAME_BUDGET {
            let Some((_, old)) = self.entries.pop_front() else {
                break;
            };
            self.bytes -= old.byte_len();
        }
        if size <= FRAME_BUDGET {
            self.entries.push_back((i, value.clone()));
            self.bytes += size;
        }
        Ok(value)
    }
}

/// Terminal smoke test uses the same readers as the desktop UI.
pub fn inspect(path: &Path) -> Result<()> {
    let started = std::time::Instant::now();
    match open_document(path, || false)? {
        Document::Slide(mut slide) => {
            let info = slide.info.clone();
            let base = info.levels[0];
            println!(
                "{} · {} × {} · {} levels · ICC {}",
                info.format,
                base.width,
                base.height,
                info.levels.len(),
                info.has_icc
            );
            let summary = |img: &RgbaImage| {
                let rgb = img.pixels().filter(|p| p[3] != 0).count();
                format!(
                    "{} × {} · {rgb} opaque or translucent pixels",
                    img.width(),
                    img.height()
                )
            };
            let preview = slide.preview(|| false)?;
            println!(
                "preview: {} · first image {} ms",
                summary(&preview),
                started.elapsed().as_millis()
            );
            let (px, py) = preview
                .enumerate_pixels()
                .filter(|(_, _, rgba)| rgba[3] > 0)
                .min_by_key(|(x, y, _)| {
                    x.abs_diff(preview.width() / 2).pow(2) + y.abs_diff(preview.height() / 2).pow(2)
                })
                .map_or((preview.width() / 2, preview.height() / 2), |(x, y, _)| {
                    (x, y)
                });
            let base_coordinate = |at: u32, length: u32, full: u32| {
                ((u64::from(2 * at + 1) * u64::from(full)) / (2 * u64::from(length))) as u32
            };
            let size = wsi::TILE;
            let center = wsi::Tile {
                level: 0,
                x: base_coordinate(px, preview.width(), base.width) / size,
                y: base_coordinate(py, preview.height(), base.height) / size,
            };
            let edge = wsi::Tile {
                level: 0,
                x: (base.width - 1) / size,
                y: (base.height - 1) / size,
            };
            println!(
                "detail: {} · level-0 origin ({}, {})",
                summary(&slide.tile(center)?),
                center.x * size,
                center.y * size
            );
            println!("edge: {}", summary(&slide.tile(edge)?));
            for name in &info.associated {
                println!("{name}: {}", summary(&slide.associated(name)?));
            }
        }
        Document::Raster(source) => println!("{}", source.full(&|| false)?.inspect()?),
        Document::Exam(exam) => {
            let mut decoder = dicom::Decoder::default();
            let mut failure = None;
            let mut first = true;
            for study in &exam.studies {
                for series in &study.series {
                    for stack in &series.stacks {
                        let indices = [0, stack.frames.len() / 2, stack.frames.len() - 1];
                        for index in std::collections::BTreeSet::from(indices) {
                            let reference = &stack.frames[index];
                            match decoder.display(reference) {
                                Ok(dicom::DisplayFrame::Color(img)) => println!(
                                    "{} · {} · frame {}/{} · {} × {} · RGB 8 bit · {:?}",
                                    series.modality,
                                    stack.label,
                                    index + 1,
                                    stack.frames.len(),
                                    img.width(),
                                    img.height(),
                                    img.get_pixel(0, 0).0
                                ),
                                Ok(dicom::DisplayFrame::Gray(img)) => {
                                    if first {
                                        println!(
                                            "first image {} ms",
                                            started.elapsed().as_millis()
                                        );
                                        first = false;
                                    }
                                    println!(
                                        "{} · {} · frame {}/{} · {} × {} · {} bits · {:?} {} · {} · {}",
                                        series.modality,
                                        stack.label,
                                        index + 1,
                                        stack.frames.len(),
                                        img.width,
                                        img.height,
                                        img.bits,
                                        img.range,
                                        img.units.as_deref().unwrap_or(""),
                                        reference.syntax,
                                        stack.sort
                                    );
                                }
                                Err(error) => {
                                    eprintln!("{error:#}");
                                    failure = Some(error);
                                }
                            }
                        }
                    }
                }
            }
            if let Some(error) = failure {
                return Err(error);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod worker_tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn switching_images_while_receiving_preview_rows() -> Result<()> {
        let file = tempfile::NamedTempFile::new()?;
        let (width, height) = (4096, 4097);
        let mut encoder = png::Encoder::new(&file, width, height);
        encoder.set_depth(png::BitDepth::One);
        encoder.set_compression(png::Compression::Fastest);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&vec![0; (width / 8 * height) as usize])?;
        writer.finish()?;

        let ctx = egui::Context::default();
        let worker = Worker::new(ctx.clone());
        let first = worker.set_source(Some(file.path().to_owned()));
        let receive = || worker.events.recv_timeout(Duration::from_secs(10));
        let (ticket, event) = receive()?;
        assert!(ticket == first);
        let Event::RasterRows(strip, budget) = event else {
            panic!("expected preview rows before the completed image");
        };
        let mut view = raster::View::start(&ctx, &strip, budget);
        view.receive(strip);
        assert_eq!(view.size(), [f64::from(width), f64::from(height)]);

        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/bitpath.png");
        let next = worker.set_source(Some(path));
        loop {
            let (ticket, event) = receive()?;
            if ticket == next {
                assert!(matches!(event, Event::Raster(_)));
                return Ok(());
            }
            // Already queued rows must keep their original source ticket.
            assert!(ticket == first);
        }
    }

    #[test]
    fn closing_invalidates_old_events_and_allows_reopening() {
        let worker = Worker::new(egui::Context::default());
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/bitpath.png");
        let first = worker.set_source(Some(path.clone()));
        let closed = worker.set_source(None);
        assert_ne!(closed.source, first.source);
        let reopened = worker.set_source(Some(path));
        loop {
            let (ticket, event) = worker.events.recv_timeout(Duration::from_secs(5)).unwrap();
            if ticket.source == reopened.source {
                assert!(matches!(event, Event::Raster(_)));
                break;
            }
            assert_eq!(ticket.source, first.source);
        }
    }
}
