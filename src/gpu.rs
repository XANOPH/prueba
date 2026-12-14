//! Lectura de la GPU mediante `sysinfo`.
//!
//! En Windows usa los contadores de rendimiento del sistema (los mismos del
//! Administrador de tareas) y DXGI, así que funciona con AMD (RX 6650 XT).

use sysinfo::Gpus;

const AMD: &str = "amd";

#[derive(Clone, Default)]
pub struct GpuStats {
    pub nombre: String,
    pub uso: f32,
    pub vram_usada: u64,
    pub vram_total: u64,
}

pub struct GpuMonitor {
    gpus: Gpus,
}

impl GpuMonitor {
    pub fn nuevo() -> Option<Self> {
        let gpus = Gpus::new_with_refreshed_list().ok()?;
        if gpus.is_empty() {
            return None;
        }
        Some(Self { gpus })
    }

    /// Prefiere la GPU AMD; si no hay, la de más VRAM.
    pub fn leer(&mut self) -> Option<GpuStats> {
        self.gpus.refresh(false);
        let g = self.gpus.iter().max_by_key(|g| {
            let es_amd = g
                .vendor()
                .map(|v| v.to_ascii_lowercase().contains(AMD) || v.contains("1002"))
                .unwrap_or(false)
                || g.model().map(|m| m.contains("Radeon")).unwrap_or(false);
            (es_amd, g.total_memory().unwrap_or(0))
        })?;
        Some(GpuStats {
            nombre: g.model().unwrap_or("GPU").to_string(),
            uso: g.usage().unwrap_or(0.0).clamp(0.0, 100.0),
            vram_usada: g.used_memory().unwrap_or(0),
            vram_total: g.total_memory().unwrap_or(0),
        })
    }
}
