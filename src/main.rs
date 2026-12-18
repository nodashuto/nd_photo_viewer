#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use image::imageops::FilterType;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};

const MAX_TEXTURE_DIM: u32 = 2560;
const MAX_TEXTURE_HEIGHT: u32 = 1440;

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
    title: String,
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
            while let Ok(job) = job_rx.recv() {
                let decoded = decode_and_resize(&job.path);
                let _ = result_tx.send(DecodeResult {
                    generation: job.generation,
                    path: job.path,
                    result: decoded,
                });
                worker_ctx.request_repaint();
            }
        });

        Self {
            texture: None,
            title: "nd photo viewer".to_string(),
            error: None,
            loading: false,
            generation: 0,
            job_tx,
            result_rx,
        }
    }

    fn request_image(&mut self, path: PathBuf) {
        self.generation += 1;
        self.loading = true;
        self.error = None;

        let _ = self.job_tx.send(DecodeJob {
            generation: self.generation,
            path,
        });
    }

    fn poll_results(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.result_rx.try_recv() {
            if msg.generation != self.generation {
                continue;
            }

            self.loading = false;
            match msg.result {
                Ok(color_image) => {
                    self.title = msg.path.to_string_lossy().into_owned();
                    self.error = None;

                    let options = egui::TextureOptions::LINEAR;
                    match &mut self.texture {
                        Some(handle) => handle.set(color_image, options),
                        None => {
                            self.texture = Some(ctx.load_texture("photo", color_image, options));
                        }
                    }

                    ctx.send_viewport_cmd(egui::ViewportCommand::Title(self.title.clone()));
                }
                Err(err) => {
                    self.texture = None;
                    self.error = Some(err);
                }
            }
        }
    }
}

fn decode_and_resize(path: &PathBuf) -> Result<egui::ColorImage, String> {
    let mut reader = image::ImageReader::open(path).map_err(|e| e.to_string())?;

    // Guard against runaway allocations on huge/corrupt files.
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(512 * 1024 * 1024);
    reader.limits(limits);

    let image = reader.decode().map_err(|e| e.to_string())?;

    let resized = if image.width() > MAX_TEXTURE_DIM || image.height() > MAX_TEXTURE_HEIGHT {
        image.resize(MAX_TEXTURE_DIM, MAX_TEXTURE_HEIGHT, FilterType::Triangle)
    } else {
        image
    };

    let rgba = resized.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];

    Ok(egui::ColorImage::from_rgba_unmultiplied(
        size,
        rgba.as_raw(),
    ))
}

impl eframe::App for PhotoViewer {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll_results(ui.ctx());

        let dropped_path = ui.ctx().input(|input| {
            input.raw.dropped_files.iter().find_map(|file| {
                let path = file.path().to_path_buf();
                (!path.as_os_str().is_empty()).then_some(path)
            })
        });

        if let Some(path) = dropped_path {
            self.request_image(path.to_path_buf());
        }

        if let Some(texture) = &self.texture {
            let available = ui.available_size();
            let ppp = ui.ctx().pixels_per_point().max(1.0);
            let tex_px = texture.resolution_vec2();
            let image_points = tex_px / ppp;

            let scale = (available.x / image_points.x.max(1.0))
                .min(available.y / image_points.y.max(1.0))
                .min(1.0);

            let display_size = image_points * scale;
            let (rect, _) = ui.allocate_exact_size(available, egui::Sense::hover());
            let image_rect = egui::Rect::from_center_size(rect.center(), display_size);

            egui::Image::new(texture).paint_at(ui, image_rect);
        } else if self.loading {
            ui.centered_and_justified(|ui| {
                ui.spinner();
            });
        } else if let Some(error) = &self.error {
            ui.centered_and_justified(|ui| {
                ui.colored_label(egui::Color32::RED, error);
            });
        } else {
            ui.centered_and_justified(|ui| {
                ui.label("Drag and drop an image here.");
            });
        }
    }
}

fn main() -> eframe::Result {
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
