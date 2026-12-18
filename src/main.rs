#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use std::path::PathBuf;

struct PhotoViewer {
    texture: Option<egui::TextureHandle>,
    title: String,
    error: Option<String>,
}

impl PhotoViewer {
    fn new() -> Self {
        Self {
            texture: None,
            title: "nd photo viewer".to_string(),
            error: None,
        }
    }

    fn load_image(&mut self, path: PathBuf, ctx: &egui::Context) {
        let result = (|| -> Result<egui::ColorImage, String> {
            // Decode the image.
            let image = image::ImageReader::open(&path)
                .map_err(|e| e.to_string())?
                .decode()
                .map_err(|e| e.to_string())?;

            // Don't keep the original full-resolution image around.
            //
            // 2560x1440 is enough for a 1080p viewer while using
            // considerably less memory than the original photograph.
            let image = image.thumbnail(2560, 1440);

            // Convert only the resized image to RGBA.
            let rgba = image.to_rgba8();

            let size = [rgba.width() as usize, rgba.height() as usize];

            Ok(egui::ColorImage::from_rgba_unmultiplied(
                size,
                rgba.as_raw(),
            ))
        })();

        match result {
            Ok(color_image) => {
                self.title = path.to_string_lossy().into_owned();
                self.error = None;

                // Replace the old GPU texture.
                self.texture =
                    Some(ctx.load_texture("photo", color_image, egui::TextureOptions::LINEAR));

                ctx.send_viewport_cmd(egui::ViewportCommand::Title(self.title.clone()));
            }

            Err(err) => {
                self.texture = None;
                self.error = Some(err);
            }
        }
    }
}

impl eframe::App for PhotoViewer {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // Handle files dropped onto the window.
        let dropped: Vec<PathBuf> = ui.ctx().input(|input| {
            input
                .raw
                .dropped_files
                .iter()
                .map(|file| file.path().to_path_buf())
                .collect()
        });

        if let Some(path) = dropped.into_iter().next() {
            self.load_image(path, ui.ctx());
        }

        if let Some(texture) = &self.texture {
            let available = ui.available_size();
	    let image_size = texture.resolution_vec2();

            let scale = (available.x / image_size.x)
                .min(available.y / image_size.y)
                .min(1.0);

            let display_size = image_size * scale;

            ui.centered_and_justified(|ui| {
                ui.image((texture.id(), display_size));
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
            let mut app = PhotoViewer::new();

            if let Some(path) = initial_path {
                app.load_image(path, &cc.egui_ctx);
            }

            Ok(Box::new(app))
        }),
    )
}
