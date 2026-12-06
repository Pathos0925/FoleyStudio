//! FoleyStudio: the FoleyRec editor as a desktop app. Mark the moments in a video that need a
//! sound (cues, for the phone app), place sound files against the picture, and save them for
//! Blender. Reads and writes the same files as tools/cue_editor/index.html.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod blender;
mod audio;
mod ffmpeg;
mod formats;
mod history;
mod link;
mod live;
mod model;
mod palette;
mod spectrogram;
mod store;
mod theme;
mod ui_side;
mod ui_stage;
mod ui_timeline;
mod video;
mod wav;
mod zipio;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod ui_tests;

fn main() -> eframe::Result<()> {
    // A file given on the command line (or by "Open with") is opened at start.
    let files: Vec<std::path::PathBuf> = std::env::args_os().skip(1).map(Into::into).collect();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("FoleyStudio")
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([1100.0, 700.0])
            .with_drag_and_drop(true)
            .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).expect("the icon is a PNG")),
        ..Default::default()
    };
    eframe::run_native("FoleyStudio", options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, files)))))
}
