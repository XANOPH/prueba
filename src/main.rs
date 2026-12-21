// Sin ventana de consola en Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod drivers;
mod gpu;
mod limpieza;
mod metrics;
mod modo_juego;
mod sistema;

fn main() -> eframe::Result<()> {
    let opciones = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Optimizador")
            .with_inner_size([1000.0, 760.0])
            .with_min_inner_size([760.0, 520.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Optimizador",
        opciones,
        Box::new(|cc| Ok(Box::new(app::App::new(cc)))),
    )
}
