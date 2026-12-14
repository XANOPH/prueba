//! Interfaz: tarjetas grandes con lo esencial, discos, modo juego y procesos.

use std::collections::VecDeque;
use std::sync::mpsc::{channel, Receiver};
use std::thread;

use eframe::egui::{self, Color32, FontId, RichText, Stroke, TextStyle, Vec2};

use crate::drivers::{self, Estado, Informe};
use crate::limpieza::{self, Categoria, Resultado};
use crate::metrics::{self, Compartido, Snapshot};
use crate::modo_juego::{self, Plan, Restaurar};

const HISTORIAL: usize = 60;

const FONDO: Color32 = Color32::from_rgb(18, 20, 26);
const TARJETA: Color32 = Color32::from_rgb(30, 33, 43);
const TEXTO: Color32 = Color32::from_rgb(240, 242, 247);
const TEXTO_SUAVE: Color32 = Color32::from_rgb(196, 202, 214);
const PISTA: Color32 = Color32::from_rgb(52, 57, 71);
const VERDE: Color32 = Color32::from_rgb(72, 209, 150);
const AMBAR: Color32 = Color32::from_rgb(245, 190, 70);
const ROJO: Color32 = Color32::from_rgb(245, 95, 95);
const ACENTO: Color32 = Color32::from_rgb(237, 60, 70);

enum EstadoJuego {
    Inactivo,
    Analizando(Receiver<Plan>),
    Plan(Plan),
    Aplicando(Receiver<Restaurar>),
    Activo(Restaurar),
}

enum EstadoDisco {
    Inactivo,
    Analizando(Receiver<Vec<Categoria>>),
    Lista(Vec<Categoria>),
    Limpiando(Receiver<Resultado>),
    Hecho(Resultado),
}

pub struct App {
    datos: Compartido,
    hist_cpu: VecDeque<f32>,
    hist_ram: VecDeque<f32>,
    hist_gpu: VecDeque<f32>,
    ultima_muestra: u64,
    juego: EstadoJuego,
    disco: EstadoDisco,
    ram_rx: Option<Receiver<u64>>,
    ram_liberada: Option<u64>,
    admin: bool,
    drivers_rx: Option<Receiver<Informe>>,
    drivers: Option<Informe>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut v = egui::Visuals::dark();
        v.panel_fill = FONDO;
        v.window_fill = FONDO;
        v.override_text_color = Some(TEXTO);
        v.faint_bg_color = Color32::from_rgb(36, 40, 51);
        cc.egui_ctx.set_visuals(v);

        let mut estilo = (*cc.egui_ctx.global_style()).clone();
        estilo
            .text_styles
            .insert(TextStyle::Body, FontId::proportional(15.5));
        estilo
            .text_styles
            .insert(TextStyle::Button, FontId::proportional(15.5));
        estilo.spacing.button_padding = Vec2::new(14.0, 7.0);
        cc.egui_ctx.set_global_style(estilo);

        let ctx = cc.egui_ctx.clone();
        let datos = metrics::iniciar(move || ctx.request_repaint());
        Self {
            datos,
            hist_cpu: VecDeque::new(),
            hist_ram: VecDeque::new(),
            hist_gpu: VecDeque::new(),
            ultima_muestra: 0,
            juego: EstadoJuego::Inactivo,
            disco: EstadoDisco::Inactivo,
            ram_rx: None,
            ram_liberada: None,
            admin: limpieza::es_admin(),
            drivers_rx: None,
            drivers: None,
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

    /// Revisa si terminó alguna tarea de fondo del modo juego.
    fn avanzar_juego(&mut self) {
        let nuevo = match &self.juego {
            EstadoJuego::Analizando(rx) => rx.try_recv().ok().map(EstadoJuego::Plan),
            EstadoJuego::Aplicando(rx) => rx.try_recv().ok().map(EstadoJuego::Activo),
            _ => None,
        };
        if let Some(n) = nuevo {
            self.juego = n;
        }

        let nuevo = match &self.disco {
            EstadoDisco::Analizando(rx) => rx.try_recv().ok().map(EstadoDisco::Lista),
            EstadoDisco::Limpiando(rx) => rx.try_recv().ok().map(EstadoDisco::Hecho),
            _ => None,
        };
        if let Some(n) = nuevo {
            self.disco = n;
        }

        if let Some(rx) = &self.drivers_rx {
            if let Ok(i) = rx.try_recv() {
                self.drivers = Some(i);
                self.drivers_rx = None;
            }
        }

        if let Some(rx) = &self.ram_rx {
            if let Ok(b) = rx.try_recv() {
                self.ram_liberada = Some(b);
                self.ram_rx = None;
            }
        }
    }

    fn panel_drivers(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        caja(ui, |ui| {
            ui.horizontal(|ui| {
                titulo(ui, "Drivers");
                ui.label(
                    RichText::new("Tarjeta gráfica, chipset, red, audio y dispositivos con error.")
                        .color(TEXTO_SUAVE),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.drivers_rx.is_some() {
                        ui.spinner();
                    } else {
                        let t = if self.drivers.is_some() {
                            "Revisar de nuevo"
                        } else {
                            "Revisar drivers"
                        };
                        if ui.button(t).clicked() {
                            let (tx, rx) = channel();
                            let c = ctx.clone();
                            thread::spawn(move || {
                                let _ = tx.send(drivers::revisar());
                                c.request_repaint();
                            });
                            self.drivers_rx = Some(rx);
                        }
                    }
                });
            });

            let Some(inf) = &self.drivers else { return };
            ui.add_space(8.0);
            if let Some(e) = &inf.error {
                ui.label(RichText::new(e).color(AMBAR));
                return;
            }
            let errores = inf
                .drivers
                .iter()
                .filter(|d| matches!(d.estado, Estado::Error(_)))
                .count();
            let antiguos = inf
                .drivers
                .iter()
                .filter(|d| d.estado == Estado::Antiguo)
                .count();
            let (resumen, color) = match (errores, antiguos) {
                (0, 0) => ("Todo al día y sin errores.".to_string(), VERDE),
                (0, a) => (
                    format!("{a} driver(s) con más de un año (la gráfica, más de 6 meses)."),
                    AMBAR,
                ),
                (e, _) => (format!("{e} dispositivo(s) con problemas."), ROJO),
            };
            ui.label(RichText::new(resumen).color(color).strong());
            if !inf.placa.is_empty() {
                ui.label(RichText::new(format!("Placa madre: {}", inf.placa)).color(TEXTO_SUAVE));
            }
            ui.add_space(6.0);

            for d in &inf.drivers {
                let (color, estado) = match &d.estado {
                    Estado::AlDia => (VERDE, "Al día".to_string()),
                    Estado::Antiguo => (AMBAR, "Antiguo, conviene actualizar".to_string()),
                    Estado::Error(e) => (ROJO, e.clone()),
                };
                ui.horizontal(|ui| {
                    punto(ui, color);
                    ui.allocate_ui_with_layout(
                        Vec2::new(380.0, 40.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_min_width(380.0);
                            ui.add(egui::Label::new(RichText::new(&d.nombre).strong()).truncate());
                            ui.label(
                                RichText::new(format!("{} · {}", d.categoria, estado))
                                    .color(color)
                                    .size(13.5),
                            );
                        },
                    );
                    let mut info = String::new();
                    if !d.version.is_empty() {
                        info = format!("v{}", d.version);
                    }
                    if !d.fecha.is_empty() {
                        info += &format!("  ·  {}", d.fecha);
                    }
                    ui.label(RichText::new(info).color(TEXTO_SUAVE));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let (false, Some(url)) = (d.estado == Estado::AlDia, &d.enlace) {
                            let t = if url.contains("amd.com") {
                                "Descargar de AMD"
                            } else {
                                "Buscar driver"
                            };
                            if ui.button(t).clicked() {
                                ctx.open_url(egui::OpenUrl::new_tab(url));
                            }
                        }
                    });
                });
                ui.add_space(4.0);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Wi-Fi, audio y otros genéricos también se actualizan desde Windows Update.")
                        .color(TEXTO_SUAVE),
                );
                if ui.button("Abrir Windows Update").clicked() {
                    drivers::abrir_windows_update();
                }
            });
        });
    }

    fn panel_limpieza(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut siguiente: Option<EstadoDisco> = None;

        caja(ui, |ui| {
            titulo(ui, "Limpieza");
            ui.add_space(6.0);

            // --- RAM ---
            ui.horizontal(|ui| {
                ui.label(RichText::new("Memoria RAM").strong());
                ui.label(
                    RichText::new("Pide a los programas que devuelvan la memoria que no usan. No cierra nada.")
                        .color(TEXTO_SUAVE),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.ram_rx.is_some() {
                        ui.spinner();
                    } else if ui.button("Liberar RAM").clicked() {
                        let (tx, rx) = channel();
                        let c = ctx.clone();
                        thread::spawn(move || {
                            let _ = tx.send(limpieza::liberar_ram());
                            c.request_repaint();
                        });
                        self.ram_rx = Some(rx);
                        self.ram_liberada = None;
                    }
                    if let Some(b) = self.ram_liberada {
                        ui.label(RichText::new(format!("Liberados {}", mb(b))).color(VERDE).strong());
                    }
                });
            });

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(8.0);

            // --- Disco ---
            match &mut self.disco {
                EstadoDisco::Inactivo | EstadoDisco::Hecho(_) => {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Espacio en disco").strong());
                        ui.label(
                            RichText::new("Busca temporales, cachés y la papelera.")
                                .color(TEXTO_SUAVE),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Analizar espacio").clicked() {
                                let (tx, rx) = channel();
                                let c = ctx.clone();
                                thread::spawn(move || {
                                    let _ = tx.send(limpieza::analizar());
                                    c.request_repaint();
                                });
                                siguiente = Some(EstadoDisco::Analizando(rx));
                            }
                            if let EstadoDisco::Hecho(r) = &self.disco {
                                let mut t = format!("Liberaste {}", mb(r.bytes));
                                if r.omitidos > 0 {
                                    t += &format!(
                                        " · {} archivos recientes o en uso no se tocaron",
                                        r.omitidos
                                    );
                                }
                                ui.label(RichText::new(t).color(VERDE).strong());
                            }
                        });
                    });
                }
                EstadoDisco::Analizando(_) | EstadoDisco::Limpiando(_) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(if matches!(self.disco, EstadoDisco::Analizando(_)) {
                            "Midiendo cuánto se puede liberar…"
                        } else {
                            "Limpiando…"
                        });
                    });
                }
                EstadoDisco::Lista(cats) => {
                    ui.label(RichText::new("Espacio en disco").strong());
                    if cats.is_empty() {
                        ui.label("No encontré nada que limpiar.");
                    }
                    for c in cats.iter_mut() {
                        ui.horizontal(|ui| {
                            ui.add_enabled_ui(c.disponible && c.bytes > 0, |ui| {
                                ui.checkbox(&mut c.marcada, RichText::new(&c.titulo).strong());
                            });
                            ui.label(
                                RichText::new(if c.archivos > 0 {
                                    format!("{} · {} archivos", mb(c.bytes), c.archivos)
                                } else {
                                    mb(c.bytes)
                                })
                                .color(if c.bytes > 0 {
                                    VERDE
                                } else {
                                    TEXTO_SUAVE
                                }),
                            );
                            let color = if c.disponible { TEXTO_SUAVE } else { AMBAR };
                            ui.label(RichText::new(&c.detalle).color(color).size(13.5));
                        });
                    }
                    ui.add_space(8.0);
                    let total: u64 = cats.iter().filter(|c| c.marcada).map(|c| c.bytes).sum();
                    ui.horizontal(|ui| {
                        let ok = ui
                            .add_enabled_ui(total > 0, |ui| boton_principal(ui, "Limpiar"))
                            .inner;
                        if ok.clicked() {
                            let lista = cats.clone();
                            let (tx, rx) = channel();
                            let c = ctx.clone();
                            thread::spawn(move || {
                                let _ = tx.send(limpieza::limpiar(&lista));
                                c.request_repaint();
                            });
                            siguiente = Some(EstadoDisco::Limpiando(rx));
                        }
                        if ui.button("Cancelar").clicked() {
                            siguiente = Some(EstadoDisco::Inactivo);
                        }
                        ui.label(
                            RichText::new(format!("Liberarás aprox. {}", mb(total)))
                                .color(TEXTO_SUAVE),
                        );
                    });
                    if !self.admin && cats.iter().any(|c| !c.disponible) {
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Algunas carpetas de Windows necesitan permisos de administrador.")
                                    .color(AMBAR),
                            );
                            if ui.button("Abrir como administrador").clicked()
                                && limpieza::reabrir_como_admin()
                            {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        });
                    }
                }
            }
        });

        if let Some(s) = siguiente {
            self.disco = s;
        }
    }

    fn panel_juego(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut siguiente: Option<EstadoJuego> = None;

        caja(ui, |ui| match &mut self.juego {
            EstadoJuego::Inactivo => {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        titulo(ui, "Modo juego");
                        ui.label(
                            RichText::new("Revisa lo que está abierto y te propone qué cerrar antes de jugar.")
                                .color(TEXTO_SUAVE),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if boton_principal(ui, "Analizar").clicked() {
                            let (tx, rx) = channel();
                            let c = ctx.clone();
                            thread::spawn(move || {
                                let _ = tx.send(modo_juego::analizar());
                                c.request_repaint();
                            });
                            siguiente = Some(EstadoJuego::Analizando(rx));
                        }
                    });
                });
            }
            EstadoJuego::Analizando(_) | EstadoJuego::Aplicando(_) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    let txt = if matches!(self.juego, EstadoJuego::Analizando(_)) {
                        "Analizando lo que está abierto…"
                    } else {
                        "Aplicando el plan… (los programas tienen unos segundos para cerrarse)"
                    };
                    ui.label(txt);
                });
            }
            EstadoJuego::Plan(plan) => {
                titulo(ui, "Plan para jugar");
                if plan.acciones.is_empty() {
                    ui.label("Todo está en orden: no hay nada que cerrar ni ajustar.");
                    if ui.button("Cerrar").clicked() {
                        siguiente = Some(EstadoJuego::Inactivo);
                    }
                    return;
                }
                ui.label(
                    RichText::new(
                        "Desmarca lo que quieras mantener. Nada se toca hasta que pulses Aplicar.",
                    )
                    .color(TEXTO_SUAVE),
                );
                ui.add_space(8.0);
                for a in plan.acciones.iter_mut() {
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut a.marcada, RichText::new(&a.titulo).strong());
                        if a.memoria > 0 {
                            ui.label(RichText::new(mb(a.memoria)).color(VERDE));
                        }
                        ui.label(RichText::new(&a.detalle).color(TEXTO_SUAVE).size(13.5));
                    });
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let n = plan.acciones.iter().filter(|a| a.marcada).count();
                    let ok = ui
                        .add_enabled_ui(n > 0, |ui| boton_principal(ui, "Aplicar"))
                        .inner;
                    if ok.clicked() {
                        let p = plan.clone();
                        let (tx, rx) = channel();
                        let c = ctx.clone();
                        thread::spawn(move || {
                            let _ = tx.send(modo_juego::aplicar(&p));
                            c.request_repaint();
                        });
                        siguiente = Some(EstadoJuego::Aplicando(rx));
                    }
                    if ui.button("Cancelar").clicked() {
                        siguiente = Some(EstadoJuego::Inactivo);
                    }
                    ui.label(
                        RichText::new(format!(
                            "Liberarás aprox. {} de RAM",
                            mb(plan.memoria_marcada())
                        ))
                        .color(TEXTO_SUAVE),
                    );
                });
            }
            EstadoJuego::Activo(r) => {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new("Modo juego activo").size(19.0).strong().color(VERDE));
                        let mut resumen = format!("Liberaste aprox. {} de RAM", mb(r.memoria_liberada));
                        if !r.cerrados.is_empty() {
                            resumen += &format!(" · cerrados: {}", r.cerrados.join(", "));
                        }
                        ui.label(RichText::new(resumen).color(TEXTO_SUAVE));
                        for e in &r.errores {
                            ui.label(RichText::new(e).color(AMBAR));
                        }
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if boton_principal(ui, "Terminar y restaurar").clicked() {
                            modo_juego::restaurar(r, true);
                            siguiente = Some(EstadoJuego::Inactivo);
                        }
                        if ui.button("Terminar sin reabrir").on_hover_text(
                            "Restaura el plan de energía pero no vuelve a abrir los programas cerrados",
                        ).clicked() {
                            modo_juego::restaurar(r, false);
                            siguiente = Some(EstadoJuego::Inactivo);
                        }
                    });
                });
            }
        });

        if let Some(s) = siguiente {
            self.juego = s;
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let s = self.datos.lock().map(|g| g.clone()).unwrap_or_default();
        if s.listo && s.muestra != self.ultima_muestra {
            self.registrar(&s);
            self.ultima_muestra = s.muestra;
        }
        self.avanzar_juego();

        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_space(6.0);
                    ui.label(RichText::new("Optimizador").size(28.0).strong());
                    ui.add_space(10.0);

                    if let Some(e) = &s.error {
                        ui.colored_label(ROJO, e);
                        return;
                    }
                    if !s.listo {
                        ui.spinner();
                        return;
                    }

                    // --- Tarjetas principales ---
                    let sep = 12.0;
                    let ancho = (ui.available_width() - 2.0 * sep) / 3.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = sep;

                        let max_nucleo = s.cpu.nucleos.iter().cloned().fold(0.0, f32::max);
                        let cpu_det = format!(
                            "{} · {:.1} GHz\nNúcleo más cargado: {:.0} %",
                            nombre_corto(&s.cpu.nombre),
                            s.cpu.frecuencia_mhz as f32 / 1000.0,
                            max_nucleo
                        );
                        tarjeta(ui, ancho, "CPU", s.cpu.uso, &cpu_det, &self.hist_cpu);

                        let ram_det = format!(
                            "{} de {}\n{} libres",
                            gb(s.ram.usada),
                            gb(s.ram.total),
                            gb(s.ram.total.saturating_sub(s.ram.usada))
                        );
                        tarjeta(
                            ui,
                            ancho,
                            "RAM",
                            pct(s.ram.usada, s.ram.total),
                            &ram_det,
                            &self.hist_ram,
                        );

                        match &s.gpu {
                            Some(g) => {
                                let det = format!(
                                    "{}\nVRAM {} de {}",
                                    nombre_corto(&g.nombre),
                                    gb(g.vram_usada),
                                    gb(g.vram_total)
                                );
                                tarjeta(ui, ancho, "GPU", g.uso, &det, &self.hist_gpu);
                            }
                            None => {
                                tarjeta_vacia(ui, ancho, "GPU", "No disponible en este sistema")
                            }
                        }
                    });

                    ui.add_space(14.0);
                    self.panel_juego(ui);
                    ui.add_space(14.0);
                    self.panel_limpieza(ui);
                    ui.add_space(14.0);
                    self.panel_drivers(ui);
                    ui.add_space(14.0);

                    // --- Discos ---
                    caja(ui, |ui| {
                        titulo(ui, "Discos");
                        ui.add_space(4.0);
                        for d in &s.discos {
                            let nombre = if d.etiqueta.is_empty() {
                                d.nombre.clone()
                            } else {
                                format!("{} ({})", d.nombre, d.etiqueta)
                            };
                            let p = pct(d.usado, d.total);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 16.0;
                                ui.allocate_ui_with_layout(
                                    Vec2::new(170.0, 22.0),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.set_min_width(170.0);
                                        ui.add(
                                            egui::Label::new(RichText::new(nombre).strong())
                                                .truncate(),
                                        )
                                    },
                                );
                                ui.vertical(|ui| {
                                    ui.add_space(6.0);
                                    ui.set_width((ui.available_width() * 0.45).max(160.0));
                                    barra(ui, p);
                                });
                                ui.label(format!(
                                    "{} libres de {}  ·  {:.0} % usado",
                                    gb(d.total - d.usado),
                                    gb(d.total),
                                    p
                                ));
                            });
                            ui.add_space(4.0);
                        }
                    });

                    ui.add_space(14.0);

                    // --- Procesos ---
                    caja(ui, |ui| {
                        ui.horizontal(|ui| {
                            titulo(ui, "Lo que más consume");
                            ui.label(RichText::new("(agrupado por programa)").color(TEXTO_SUAVE));
                        });
                        ui.add_space(6.0);
                        egui::Grid::new("procesos")
                            .num_columns(3)
                            .striped(true)
                            .spacing([28.0, 7.0])
                            .min_col_width(110.0)
                            .show(ui, |ui| {
                                ui.label(RichText::new("Programa").color(TEXTO_SUAVE));
                                ui.label(RichText::new("RAM").color(TEXTO_SUAVE));
                                ui.label(RichText::new("CPU").color(TEXTO_SUAVE));
                                ui.end_row();
                                for p in s.procesos.iter().take(15) {
                                    ui.label(&p.nombre);
                                    ui.label(mb(p.memoria));
                                    ui.label(format!("{:.1} %", p.cpu));
                                    ui.end_row();
                                }
                            });
                    });
                    ui.add_space(10.0);
                });
        });
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Si se cierra la app en modo juego, al menos se devuelve el plan de energía.
        if let EstadoJuego::Activo(r) = &self.juego {
            modo_juego::restaurar(r, false);
        }
    }
}

// ---------- Componentes ----------

fn punto(ui: &mut egui::Ui, color: Color32) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(12.0, 12.0), egui::Sense::hover());
    ui.painter().circle_filled(r.center(), 5.0, color);
}

fn titulo(ui: &mut egui::Ui, t: &str) {
    ui.label(RichText::new(t).size(18.0).strong());
}

fn boton_principal(ui: &mut egui::Ui, t: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(t).strong().color(Color32::WHITE).size(16.0))
            .fill(ACENTO)
            .corner_radius(8.0),
    )
}

fn caja(ui: &mut egui::Ui, contenido: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(TARJETA)
        .corner_radius(10.0)
        .inner_margin(16.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            contenido(ui);
        });
}

fn tarjeta(
    ui: &mut egui::Ui,
    ancho: f32,
    nombre: &str,
    valor: f32,
    detalle: &str,
    hist: &VecDeque<f32>,
) {
    egui::Frame::new()
        .fill(TARJETA)
        .corner_radius(10.0)
        .inner_margin(16.0)
        .show(ui, |ui| {
            ui.set_width(ancho - 32.0);
            ui.set_min_height(190.0);
            ui.vertical(|ui| {
                ui.label(RichText::new(nombre).size(17.0).strong().color(TEXTO_SUAVE));
                ui.label(
                    RichText::new(format!("{:.0} %", valor))
                        .size(40.0)
                        .strong()
                        .color(color_nivel(valor)),
                );
                barra(ui, valor);
                ui.add_space(6.0);
                ui.label(RichText::new(detalle).size(14.5).color(TEXTO_SUAVE));
                ui.add_space(6.0);
                grafica(ui, hist, color_nivel(valor));
            });
        });
}

fn tarjeta_vacia(ui: &mut egui::Ui, ancho: f32, nombre: &str, msg: &str) {
    egui::Frame::new()
        .fill(TARJETA)
        .corner_radius(10.0)
        .inner_margin(16.0)
        .show(ui, |ui| {
            ui.set_width(ancho - 32.0);
            ui.set_min_height(190.0);
            ui.vertical(|ui| {
                ui.label(RichText::new(nombre).size(17.0).strong().color(TEXTO_SUAVE));
                ui.label(RichText::new("—").size(40.0).color(TEXTO_SUAVE));
                ui.label(RichText::new(msg).size(14.5).color(TEXTO_SUAVE));
            });
        });
}

fn barra(ui: &mut egui::Ui, valor: f32) {
    let (r, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 10.0), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, 5.0, PISTA);
    let mut lleno = r;
    lleno.set_width(r.width() * (valor / 100.0).clamp(0.0, 1.0));
    p.rect_filled(lleno, 5.0, color_nivel(valor));
}

fn grafica(ui: &mut egui::Ui, hist: &VecDeque<f32>, color: Color32) {
    let (r, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 40.0), egui::Sense::hover());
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
        .add(egui::Shape::line(puntos, Stroke::new(2.0, color)));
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
