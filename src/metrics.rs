//! Recolección de métricas del sistema en un hilo de fondo.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use sysinfo::{Disks, ProcessesToUpdate, System};

use crate::gpu::{GpuMonitor, GpuStats};

/// Cada cuánto se actualizan los datos.
const INTERVALO: Duration = Duration::from_secs(1);
/// Con la ventana minimizada casi no se mide, para no quitarle recursos al juego.
const INTERVALO_MINIMIZADA: Duration = Duration::from_secs(10);
/// El espacio en disco cambia poco; leerlo cada segundo no aporta nada.
const INTERVALO_DISCOS: Duration = Duration::from_secs(10);

/// Verdadero mientras la ventana está minimizada.
pub static MINIMIZADA: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Default)]
pub struct CpuStats {
    pub nombre: String,
    pub uso: f32,
    pub nucleos: Vec<f32>,
    pub frecuencia_mhz: u64,
}

#[derive(Clone, Default)]
pub struct MemStats {
    pub usada: u64,
    pub total: u64,
}

#[derive(Clone, Default)]
pub struct DiscoStats {
    pub nombre: String,
    pub etiqueta: String,
    pub usado: u64,
    pub total: u64,
}

#[derive(Clone, Default)]
pub struct ProcesoInfo {
    pub nombre: String,
    pub cpu: f32,
    pub memoria: u64,
}

#[derive(Clone, Default)]
pub struct Snapshot {
    pub cpu: CpuStats,
    pub ram: MemStats,
    pub gpu: Option<GpuStats>,
    pub discos: Vec<DiscoStats>,
    pub procesos: Vec<ProcesoInfo>,
    pub listo: bool,
    /// Número de muestra; cambia en cada actualización.
    pub muestra: u64,
    pub error: Option<String>,
}

pub type Compartido = Arc<Mutex<Snapshot>>;

/// Lanza el hilo recolector. `repintar` se llama tras cada actualización.
pub fn iniciar(repintar: impl Fn() + Send + 'static) -> Compartido {
    let datos: Compartido = Arc::new(Mutex::new(Snapshot::default()));
    let salida = datos.clone();

    thread::spawn(move || {
        let (mut sys, mut discos) = match (System::new_all(), Disks::new_with_refreshed_list()) {
            (Ok(s), Ok(d)) => (s, d),
            (Err(e), _) | (_, Err(e)) => {
                if let Ok(mut s) = salida.lock() {
                    s.error = Some(format!("No se pudo leer el sistema: {e}"));
                }
                repintar();
                return;
            }
        };
        let mut gpu = GpuMonitor::nuevo();
        let nucleos_logicos = sys.cpus().len().max(1) as f32;

        // El uso de CPU necesita dos lecturas separadas en el tiempo.
        thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);

        let mut muestra = 0u64;
        let mut discos_leidos = Instant::now();
        loop {
            muestra += 1;
            sys.refresh_cpu_all();
            sys.refresh_memory();
            sys.refresh_processes(ProcessesToUpdate::All, true);
            if discos_leidos.elapsed() >= INTERVALO_DISCOS {
                discos.refresh(true);
                discos_leidos = Instant::now();
            }

            let cpus = sys.cpus();
            let cpu = CpuStats {
                nombre: cpus
                    .first()
                    .map(|c| c.brand().trim().to_string())
                    .unwrap_or_default(),
                uso: sys.global_cpu_usage(),
                nucleos: cpus.iter().map(|c| c.usage()).collect(),
                frecuencia_mhz: cpus.first().map(|c| c.frequency()).unwrap_or(0),
            };

            let ram = MemStats {
                usada: sys.used_memory(),
                total: sys.total_memory(),
            };

            let mut discos_v = discos
                .iter()
                .map(|d| DiscoStats {
                    nombre: d
                        .mount_point()
                        .to_string_lossy()
                        .trim_end_matches('\\')
                        .to_string(),
                    etiqueta: d.name().to_string_lossy().to_string(),
                    usado: d.total_space().saturating_sub(d.available_space()),
                    total: d.total_space(),
                })
                .filter(|d| d.total > 0)
                .collect::<Vec<_>>();
            discos_v.sort_by(|a, b| a.nombre.cmp(&b.nombre));
            discos_v.dedup_by(|a, b| a.nombre == b.nombre);

            // Agrupamos por nombre: navegadores y juegos abren muchos procesos.
            let mut grupos: HashMap<String, ProcesoInfo> = HashMap::new();
            for (pid, p) in sys.processes() {
                let nombre = p.name().to_string_lossy();
                // En Linux sysinfo también lista hilos; los ignoramos.
                if nombre.is_empty() || pid.as_u32() == 0 || p.thread_kind().is_some() {
                    continue;
                }
                let g = grupos
                    .entry(nombre.to_lowercase())
                    .or_insert_with(|| ProcesoInfo {
                        nombre: nombre.to_string(),
                        ..Default::default()
                    });
                g.cpu += p.cpu_usage() / nucleos_logicos;
                g.memoria += p.memory();
            }
            let agrupados = grupos.into_values().collect();

            let gpu_stats = gpu.as_mut().map(|g| g.leer());

            if let Ok(mut s) = salida.lock() {
                *s = Snapshot {
                    cpu,
                    ram,
                    gpu: gpu_stats,
                    discos: discos_v,
                    procesos: agrupados,
                    listo: true,
                    muestra,
                    error: None,
                };
            }
            repintar();
            esperar();
        }
    });

    datos
}

/// Espera hasta la próxima lectura; al restaurar la ventana mide enseguida.
fn esperar() {
    let inicio = Instant::now();
    loop {
        thread::sleep(INTERVALO);
        if !MINIMIZADA.load(Ordering::Relaxed) || inicio.elapsed() >= INTERVALO_MINIMIZADA {
            return;
        }
    }
}
