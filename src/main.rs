//! MeloDyx pour ordinateur : YouTube Music sans pub, bibliothèque hors ligne, synchronisation avec le téléphone.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> eframe::Result {
    let core = melodyx::core::Core::open();
    core.start();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default().with_title("MéloDyx").with_app_id("melodyx").with_inner_size([1240.0, 820.0]).with_min_inner_size([900.0, 600.0])
            .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon-256.png")).unwrap_or_default()),
        ..Default::default()
    };
    // Sur Mac, comme Musique : pas de barre de titre, les boutons de la fenêtre se posent sur la barre latérale
    let mut options = options;
    if melodyx::theme::mac_chrome() {
        options.viewport = options.viewport.with_fullsize_content_view(true).with_titlebar_shown(false).with_title_shown(false);
    }
    eframe::run_native("MéloDyx", options, Box::new(move |cc| {
        let mut app = melodyx::ui::App::new(cc, core);
        app.warm_up();
        Ok(Box::new(app))
    }))
}
