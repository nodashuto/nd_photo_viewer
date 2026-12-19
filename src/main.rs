#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use image::imageops::FilterType;
use image::metadata::Orientation;
use image::ImageDecoder;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

const MAX_TEXTURE_WIDTH: u32 = 2560;
const MAX_TEXTURE_HEIGHT: u32 = 1440;
const MAX_SOURCE_DIM: u32 = 32_768;
const MAX_DECODE_ALLOC: u64 = 1024 * 1024 * 1024;

struct DecodeJob {
    generation: u64,
    path: PathBuf,
}

struct DecodeResult {
    generation: u64,
    path: PathBuf,
    result: Result<egui::ColorImage, String>,
}

struct PhotoViewer {
    texture: Option<egui::TextureHandle>,
    error: Option<String>,
    loading: bool,
    generation: u64,
    job_tx: Sender<DecodeJob>,
    result_rx: Receiver<DecodeResult>,
}

impl PhotoViewer {
    fn new(ctx: &egui::Context) -> Self {
        let (job_tx, job_rx) = mpsc::channel::<DecodeJob>();
        let (result_tx, result_rx) = mpsc::channel::<DecodeResult>();

        let worker_ctx = ctx.clone();
        std::thread::spawn(move || {
            while let Ok(mut job) = job_rx.recv() {
                // Skip straight to the newest queued job; older ones are stale.
                while let Ok(newer) = job_rx.try_recv() {
                    job = newer;
                }

                // A decoder panic must not kill the worker thread.
                let decoded =
                    panic::catch_unwind(AssertUnwindSafe(|| decode_and_resize(&job.path)))
                        .unwrap_or_else(|_| Err("The decoder crashed on this file.".to_string()));

                let sent = result_tx.send(DecodeResult {
                    generation: job.generation,
                    path: job.path,
                    result: decoded,
                });
                if sent.is_err() {
                    break; // UI side is gone.
                }
                worker_ctx.request_repaint();
            }
        });

        Self {
            texture: None,
            error: None,
            loading: false,
            generation: 0,
            job_tx,
            result_rx,
        }
    }

    fn request_image(&mut self, path: PathBuf) {
        self.generation += 1;

        let job = DecodeJob {
            generation: self.generation,
            path,
        };

        match self.job_tx.send(job) {
            Ok(()) => {
                self.loading = true;
                self.error = None;
            }
            Err(_) => {
                self.loading = false;
                self.error = Some("Image decoder thread is not running.".to_string());
            }
        }
    }

    fn poll_results(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.result_rx.try_recv() {
            if msg.generation != self.generation {
                continue;
            }

            self.loading = false;
            match msg.result {
                Ok(color_image) => {
                    self.error = None;

                    let options = egui::TextureOptions::LINEAR;
                    match &mut self.texture {
                        Some(handle) => handle.set(color_image, options),
                        None => {
                            self.texture = Some(ctx.load_texture("photo", color_image, options));
                        }
                    }

                    ctx.send_viewport_cmd(egui::ViewportCommand::Title(window_title(&msg.path)));
                }
                Err(err) => {
                    // Keep the previous image on screen; just report the error.
                    self.error = Some(format!("{}: {}", file_label(&msg.path), err));
                }
            }
        }
    }
}

fn file_label(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

fn window_title(path: &Path) -> String {
    format!("{} - Photo Viewer", file_label(path))
}

fn decode_and_resize(path: &Path) -> Result<egui::ColorImage, String> {
    let mut reader = image::ImageReader::open(path)
        .map_err(|e| e.to_string())?
        .with_guessed_format() // don't trust the file extension
        .map_err(|e| e.to_string())?;

    // Guard against runaway allocations on huge/corrupt files.
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    limits.max_image_width = Some(MAX_SOURCE_DIM);
    limits.max_image_height = Some(MAX_SOURCE_DIM);
    reader.limits(limits);

    let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);

    let mut image = image::DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    image.apply_orientation(orientation);

    let has_alpha = image.color().has_alpha();

    let image = if image.width() > MAX_TEXTURE_WIDTH || image.height() > MAX_TEXTURE_HEIGHT {
        image.resize(MAX_TEXTURE_WIDTH, MAX_TEXTURE_HEIGHT, FilterType::Triangle)
    } else {
        image
    };

    if has_alpha {
        let rgba = image.to_rgba8();
        let size = [rgba.width() as usize, rgba.height() as usize];
        Ok(egui::ColorImage::from_rgba_unmultiplied(
            size,
            rgba.as_raw(),
        ))
    } else {
        let rgb = image.to_rgb8();
        let size = [rgb.width() as usize, rgb.height() as usize];
        Ok(egui::ColorImage::from_rgb(size, rgb.as_raw()))
    }
}

impl eframe::App for PhotoViewer {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll_results(ui.ctx());

        let (dropped_path, hovering) = ui.ctx().input(|input| {
            let dropped = input
                .raw
                .dropped_files
                .iter()
                .map(|file| file.path().to_path_buf())
                .find(|p| !p.as_os_str().is_empty());
            (dropped, !input.raw.hovered_files.is_empty())
        });

        if let Some(path) = dropped_path {
            self.request_image(path);
        }

        let available = ui.available_size();
        let (rect, _) = ui.allocate_exact_size(available, egui::Sense::hover());

        if let Some(texture) = &self.texture {
            let ppp = ui.ctx().pixels_per_point().max(1.0);
	    let image_points = texture.resolution_vec2() / ppp;

            if image_points.x >= 1.0 && image_points.y >= 1.0 {
                let scale = (available.x / image_points.x)
                    .min(available.y / image_points.y)
                    .min(1.0);

                let image_rect = egui::Rect::from_center_size(rect.center(), image_points * scale);
                egui::Image::new(texture).paint_at(ui, image_rect);
            }
        } else if self.error.is_none() && !self.loading {
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Drag and drop an image here.",
                egui::FontId::proportional(16.0),
                ui.visuals().text_color(),
            );
        }

        // Loading overlay (shown even while an older image is still displayed).
        if self.loading {
            let spinner_rect = egui::Rect::from_center_size(rect.center(), egui::vec2(32.0, 32.0));
            ui.put(spinner_rect, egui::Spinner::new().size(32.0));
        }

        // Error banner at the bottom; does not replace the current image.
        if let Some(error) = &self.error {
            let galley = ui.painter().layout(
                error.clone(),
                egui::FontId::proportional(14.0),
                egui::Color32::WHITE,
                (rect.width() - 32.0).max(50.0),
            );
            let pos = egui::pos2(
                rect.center().x - galley.size().x / 2.0,
                rect.bottom() - galley.size().y - 16.0,
            );
            let bg = egui::Rect::from_min_size(pos, galley.size()).expand(8.0);
            ui.painter().rect_filled(
                bg,
                6.0,
                egui::Color32::from_rgba_unmultiplied(160, 0, 0, 220),
            );
            ui.painter().galley(pos, galley, egui::Color32::WHITE);
        }

        // Drag-hover feedback.
        if hovering {
            ui.painter()
                .rect_filled(rect, 0.0, egui::Color32::from_black_alpha(160));
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Drop image to open",
                egui::FontId::proportional(24.0),
                egui::Color32::WHITE,
            );
        }
    }
}

fn install_panic_log() {
    let default_hook = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        // In release builds on Windows there is no console, so persist panics.
        let log = std::env::temp_dir().join("nd_photo_viewer_panic.log");
        let _ = std::fs::write(&log, format!("{info}\n"));
        default_hook(info);
    }));
}

fn main() -> eframe::Result {
    install_panic_log();

    let initial_path = std::env::args_os().nth(1).map(PathBuf::from);

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([900.0, 600.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Photo Viewer",
        options,
        Box::new(move |cc| {
            let mut app = PhotoViewer::new(&cc.egui_ctx);

            if let Some(path) = initial_path {
                app.request_image(path);
            }

            Ok(Box::new(app))
        }),
    )
}
