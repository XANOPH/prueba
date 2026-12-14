//! Recolección de métricas del sistema en un hilo de fondo.

use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use sysinfo::{Disks, ProcessesToUpdate, System};

use crate::gpu::{GpuMonitor, GpuStats};

/// Cada cuánto se actualizan los datos.
pub const INTERVALO: Duration = Duration::from_millis(1000);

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
    #[allow(dead_code)] // se usará en el modo juego
    pub pid: u32,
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
        loop {
            muestra += 1;
            sys.refresh_cpu_all();
            sys.refresh_memory();
            sys.refresh_processes(ProcessesToUpdate::All, true);
            discos.refresh(true);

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

            let discos_v = discos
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
            let mut discos_v = discos_v;
            discos_v.sort_by(|a, b| a.nombre.cmp(&b.nombre));
            discos_v.dedup_by(|a, b| a.nombre == b.nombre);

            // Agrupamos por nombre: navegadores y juegos abren muchos procesos.
            let mut agrupados: Vec<ProcesoInfo> = Vec::new();
            for (pid, p) in sys.processes() {
                let nombre = p.name().to_string_lossy().to_string();
                // En Linux sysinfo también lista hilos; los ignoramos.
                if nombre.is_empty() || pid.as_u32() == 0 || p.thread_kind().is_some() {
                    continue;
                }
                let cpu = p.cpu_usage() / nucleos_logicos;
                let mem = p.memory();
                match agrupados
                    .iter_mut()
                    .find(|x| x.nombre.eq_ignore_ascii_case(&nombre))
                {
                    Some(x) => {
                        x.cpu += cpu;
                        x.memoria += mem;
                    }
                    None => agrupados.push(ProcesoInfo {
                        pid: pid.as_u32(),
                        nombre,
                        cpu,
                        memoria: mem,
                    }),
                }
            }
            agrupados.sort_by(|a, b| b.memoria.cmp(&a.memoria));
            agrupados.truncate(30);

            let gpu_stats = gpu.as_mut().and_then(|g| g.leer());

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
            thread::sleep(INTERVALO);
        }
    });

    datos
}
