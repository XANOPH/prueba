//! Interfaz: tarjetas grandes con lo esencial y lista de procesos.

use std::collections::VecDeque;

use eframe::egui::{self, Color32, RichText, Stroke, Vec2};

use crate::metrics::{self, Compartido, Snapshot};

const HISTORIAL: usize = 60;

const FONDO: Color32 = Color32::from_rgb(18, 20, 26);
const TARJETA: Color32 = Color32::from_rgb(28, 31, 40);
const TEXTO_SUAVE: Color32 = Color32::from_rgb(150, 156, 170);
const VERDE: Color32 = Color32::from_rgb(72, 199, 142);
const AMBAR: Color32 = Color32::from_rgb(240, 180, 60);
const ROJO: Color32 = Color32::from_rgb(237, 85, 85);

pub struct App {
    datos: Compartido,
    hist_cpu: VecDeque<f32>,
    hist_ram: VecDeque<f32>,
    hist_gpu: VecDeque<f32>,
    ultima_muestra: u64,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut estilo = egui::Visuals::dark();
        estilo.panel_fill = FONDO;
        estilo.window_fill = FONDO;
        cc.egui_ctx.set_visuals(estilo);

        let ctx = cc.egui_ctx.clone();
        let datos = metrics::iniciar(move || ctx.request_repaint());
        Self {
            datos,
            hist_cpu: VecDeque::new(),
            hist_ram: VecDeque::new(),
            hist_gpu: VecDeque::new(),
            ultima_muestra: 0,
        }
    }

    fn registrar(&mut self, s: &Snapshot) {
        let empujar = |h: &mut VecDeque<f32>, v: f32| {
            h.push_back(v);
            while h.len() > HISTORIAL {
                h.pop_front();
            }
        };
        empujar(&mut self.hist_cpu, s.cpu.uso);
        empujar(&mut self.hist_ram, pct(s.ram.usada, s.ram.total));
        if let Some(g) = &s.gpu {
            empujar(&mut self.hist_gpu, g.uso);
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let s = self.datos.lock().map(|g| g.clone()).unwrap_or_default();

        // Registrar historial una vez por cada muestra nueva.
        if s.listo && s.muestra != self.ultima_muestra {
            self.registrar(&s);
            self.ultima_muestra = s.muestra;
        }

        egui::CentralPanel::default().show(ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Optimizador").size(26.0).strong());
                ui.label(RichText::new("· monitoreo").size(18.0).color(TEXTO_SUAVE));
            });
            ui.add_space(10.0);

            if let Some(e) = &s.error {
                ui.colored_label(ROJO, e);
                return;
            }
            if !s.listo {
                ui.centered_and_justified(|ui| {
                    ui.spinner();
                });
                return;
            }

            // --- Tarjetas principales ---
            let ancho = (ui.available_width() - 3.0 * 12.0) / 4.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;

                let cpu_det = format!(
                    "{} · {:.1} GHz",
                    nombre_corto(&s.cpu.nombre),
                    s.cpu.frecuencia_mhz as f32 / 1000.0
                );
                tarjeta(ui, ancho, "CPU", s.cpu.uso, &cpu_det, &self.hist_cpu);

                let ram_pct = pct(s.ram.usada, s.ram.total);
                let ram_det = format!("{} de {}", gb(s.ram.usada), gb(s.ram.total));
                tarjeta(ui, ancho, "RAM", ram_pct, &ram_det, &self.hist_ram);

                match &s.gpu {
                    Some(g) => {
                        let det = format!(
                            "{} · VRAM {} / {}",
                            nombre_corto(&g.nombre),
                            gb(g.vram_usada),
                            gb(g.vram_total)
                        );
                        tarjeta(ui, ancho, "GPU", g.uso, &det, &self.hist_gpu);
                    }
                    None => tarjeta_vacia(ui, ancho, "GPU", "No disponible en este sistema"),
                }

                // Disco: el más lleno es el que importa.
                match s
                    .discos
                    .iter()
                    .max_by(|a, b| pct(a.usado, a.total).total_cmp(&pct(b.usado, b.total)))
                {
                    Some(d) => {
                        let det = format!("{} · {} libres", d.nombre, gb(d.total - d.usado));
                        tarjeta(
                            ui,
                            ancho,
                            "Disco",
                            pct(d.usado, d.total),
                            &det,
                            &VecDeque::new(),
                        );
                    }
                    None => tarjeta_vacia(ui, ancho, "Disco", "Sin discos"),
                }
            });

            ui.add_space(14.0);

            // --- Núcleos de CPU ---
            caja(ui, |ui| {
                ui.label(RichText::new("Núcleos de CPU").size(15.0).strong());
                ui.add_space(6.0);
                let n = s.cpu.nucleos.len().max(1) as f32;
                let w = ((ui.available_width() - (n - 1.0) * 4.0) / n).max(6.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for &u in &s.cpu.nucleos {
                        barra_vertical(ui, Vec2::new(w, 40.0), u);
                    }
                });
            });

            ui.add_space(14.0);

            // --- Procesos ---
            caja(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Lo que más consume").size(15.0).strong());
                    ui.label(RichText::new("(agrupado por programa)").color(TEXTO_SUAVE));
                });
                ui.add_space(6.0);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        egui::Grid::new("procesos")
                            .num_columns(3)
                            .striped(true)
                            .spacing([24.0, 6.0])
                            .min_col_width(90.0)
                            .show(ui, |ui| {
                                ui.label(RichText::new("Programa").color(TEXTO_SUAVE));
                                ui.label(RichText::new("RAM").color(TEXTO_SUAVE));
                                ui.label(RichText::new("CPU").color(TEXTO_SUAVE));
                                ui.end_row();
                                for p in &s.procesos {
                                    ui.label(&p.nombre);
                                    ui.label(mb(p.memoria));
                                    ui.label(format!("{:.1} %", p.cpu));
                                    ui.end_row();
                                }
                            });
                    });
            });
        });
    }
}

// ---------- Componentes ----------

fn caja(ui: &mut egui::Ui, contenido: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(TARJETA)
        .corner_radius(10.0)
        .inner_margin(14.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            contenido(ui);
        });
}

fn tarjeta(
    ui: &mut egui::Ui,
    ancho: f32,
    titulo: &str,
    valor: f32,
    detalle: &str,
    hist: &VecDeque<f32>,
) {
    egui::Frame::new()
        .fill(TARJETA)
        .corner_radius(10.0)
        .inner_margin(14.0)
        .show(ui, |ui| {
            ui.set_width(ancho - 28.0);
            ui.vertical(|ui| {
                ui.label(RichText::new(titulo).size(15.0).color(TEXTO_SUAVE));
                ui.label(
                    RichText::new(format!("{:.0} %", valor))
                        .size(38.0)
                        .strong()
                        .color(color_nivel(valor)),
                );
                barra(ui, valor);
                ui.add_space(4.0);
                ui.label(RichText::new(detalle).size(12.5).color(TEXTO_SUAVE));
                ui.add_space(6.0);
                grafica(ui, hist, color_nivel(valor));
            });
        });
}

fn tarjeta_vacia(ui: &mut egui::Ui, ancho: f32, titulo: &str, msg: &str) {
    egui::Frame::new()
        .fill(TARJETA)
        .corner_radius(10.0)
        .inner_margin(14.0)
        .show(ui, |ui| {
            ui.set_width(ancho - 28.0);
            ui.vertical(|ui| {
                ui.label(RichText::new(titulo).size(15.0).color(TEXTO_SUAVE));
                ui.label(RichText::new("—").size(38.0).color(TEXTO_SUAVE));
                ui.label(RichText::new(msg).size(12.5).color(TEXTO_SUAVE));
            });
        });
}

fn barra(ui: &mut egui::Ui, valor: f32) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 8.0), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, 4.0, Color32::from_rgb(45, 49, 61));
    let mut lleno = r;
    lleno.set_width(r.width() * (valor / 100.0).clamp(0.0, 1.0));
    p.rect_filled(lleno, 4.0, color_nivel(valor));
}

fn barra_vertical(ui: &mut egui::Ui, tam: Vec2, valor: f32) {
    let (r, resp) = ui.allocate_exact_size(tam, egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, 3.0, Color32::from_rgb(45, 49, 61));
    let alto = r.height() * (valor / 100.0).clamp(0.0, 1.0);
    let lleno = egui::Rect::from_min_max(egui::pos2(r.left(), r.bottom() - alto), r.max);
    p.rect_filled(lleno, 3.0, color_nivel(valor));
    resp.on_hover_text(format!("{:.0} %", valor));
}

fn grafica(ui: &mut egui::Ui, hist: &VecDeque<f32>, color: Color32) {
    let (r, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), egui::Sense::hover());
    if hist.len() < 2 {
        return;
    }
    let paso = r.width() / (HISTORIAL - 1) as f32;
    let inicio = r.right() - paso * (hist.len() - 1) as f32;
    let puntos: Vec<egui::Pos2> = hist
        .iter()
        .enumerate()
        .map(|(i, v)| {
            egui::pos2(
                inicio + i as f32 * paso,
                r.bottom() - r.height() * (v / 100.0).clamp(0.0, 1.0),
            )
        })
        .collect();
    ui.painter()
        .add(egui::Shape::line(puntos, Stroke::new(1.8, color)));
}

// ---------- Utilidades ----------

fn color_nivel(v: f32) -> Color32 {
    if v < 60.0 {
        VERDE
    } else if v < 85.0 {
        AMBAR
    } else {
        ROJO
    }
}

fn pct(usado: u64, total: u64) -> f32 {
    if total == 0 {
        0.0
    } else {
        usado as f32 / total as f32 * 100.0
    }
}

fn gb(b: u64) -> String {
    format!("{:.1} GB", b as f64 / 1024f64.powi(3))
}

fn mb(b: u64) -> String {
    let m = b as f64 / 1024f64.powi(2);
    if m >= 1024.0 {
        gb(b)
    } else {
        format!("{:.0} MB", m)
    }
}

/// "AMD Ryzen 5 5600X 6-Core Processor" -> "Ryzen 5 5600X"
fn nombre_corto(n: &str) -> String {
    let n = n
        .replace("AMD ", "")
        .replace("(TM)", "")
        .replace("(R)", "")
        .replace(" Series", "");
    let n = n.split(" 6-Core").next().unwrap_or(&n);
    let n = n.split(" Processor").next().unwrap_or(n);
    n.trim().to_string()
}
