//! Lectura de la GPU: uso y memoria de video de todo el sistema.
//!
//! Usa los mismos contadores que el Administrador de tareas:
//! - `GPU Engine`: el uso de cada motor (3D, copia, video…) por proceso. El uso de
//!   la GPU es el del motor más ocupado; sumar todos los motores daría de más.
//! - `GPU Adapter Memory`: la VRAM ocupada por todos los programas. DXGI
//!   (`QueryVideoMemoryInfo`) solo informa la de la propia app, no sirve aquí.

#[cfg(any(windows, test))]
use std::collections::HashMap;

#[derive(Clone, Default)]
pub struct GpuStats {
    pub nombre: String,
    pub uso: f32,
    pub vram_usada: u64,
    pub vram_total: u64,
}

/// Texto con el que los contadores identifican a una GPU.
#[cfg(any(windows, test))]
fn etiqueta_luid(alto: i32, bajo: u32) -> String {
    format!("luid_0x{:08x}_0x{:08x}_", alto as u32, bajo)
}

/// Uso de la GPU: suma los procesos de cada motor y toma el motor más ocupado.
/// Instancia: `pid_1234_luid_0x00000000_0x0000C5E1_phys_0_eng_0_engtype_3D`.
#[cfg(any(windows, test))]
fn uso_gpu(muestras: &[(String, f64)], luid: &str) -> f32 {
    let mut motores: HashMap<String, f64> = HashMap::new();
    for (instancia, valor) in muestras {
        let i = instancia.to_ascii_lowercase();
        if let Some(pos) = i.find(luid) {
            *motores
                .entry(i[pos + luid.len()..].to_string())
                .or_default() += valor;
        }
    }
    motores.into_values().fold(0.0, f64::max).clamp(0.0, 100.0) as f32
}

#[cfg(any(windows, test))]
fn vram_usada(muestras: &[(String, f64)], luid: &str) -> u64 {
    muestras
        .iter()
        .filter(|(i, _)| i.to_ascii_lowercase().contains(luid))
        .map(|(_, v)| *v)
        .sum::<f64>() as u64
}

#[cfg(windows)]
pub use lectura::GpuMonitor;

#[cfg(windows)]
mod lectura {
    use super::*;
    use windows::core::{w, PCWSTR};
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
    };
    use windows::Win32::System::Performance::{
        PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
        PdhOpenQueryW, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY,
    };

    const VENDEDOR_AMD: u32 = 0x1002;

    pub struct GpuMonitor {
        nombre: String,
        luid: String,
        vram_total: u64,
        consulta: PDH_HQUERY,
        uso: Option<PDH_HCOUNTER>,
        memoria: Option<PDH_HCOUNTER>,
    }

    impl GpuMonitor {
        /// Elige la GPU AMD; si no hay, la de más VRAM.
        pub fn nuevo() -> Option<Self> {
            unsafe {
                let fabrica: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
                let mut mejor = None;
                let mut n = 0;
                while let Ok(adaptador) = fabrica.EnumAdapters1(n) {
                    n += 1;
                    let Ok(d) = adaptador.GetDesc1() else {
                        continue;
                    };
                    if d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                        continue;
                    }
                    let orden = (d.VendorId == VENDEDOR_AMD, d.DedicatedVideoMemory);
                    if mejor.as_ref().is_none_or(|(o, _)| orden > *o) {
                        mejor = Some((orden, d));
                    }
                }
                let (_, d) = mejor?;

                let mut consulta = PDH_HQUERY::default();
                if PdhOpenQueryW(PCWSTR::null(), 0, &mut consulta) != 0 {
                    return None;
                }
                let contador = |ruta: PCWSTR| {
                    let mut c = PDH_HCOUNTER::default();
                    (PdhAddEnglishCounterW(consulta, ruta, 0, &mut c) == 0).then_some(c)
                };
                let uso = contador(w!(r"\GPU Engine(*)\Utilization Percentage"));
                let memoria = contador(w!(r"\GPU Adapter Memory(*)\Dedicated Usage"));
                // El uso necesita dos lecturas: esta es la primera.
                PdhCollectQueryData(consulta);

                let fin = d.Description.iter().position(|c| *c == 0);
                Some(Self {
                    nombre: String::from_utf16_lossy(
                        &d.Description[..fin.unwrap_or(d.Description.len())],
                    ),
                    luid: etiqueta_luid(d.AdapterLuid.HighPart, d.AdapterLuid.LowPart),
                    vram_total: d.DedicatedVideoMemory as u64,
                    consulta,
                    uso,
                    memoria,
                })
            }
        }

        pub fn leer(&mut self) -> GpuStats {
            unsafe { PdhCollectQueryData(self.consulta) };
            GpuStats {
                nombre: self.nombre.clone(),
                uso: uso_gpu(&muestras(self.uso), &self.luid),
                vram_usada: vram_usada(&muestras(self.memoria), &self.luid),
                vram_total: self.vram_total,
            }
        }
    }

    impl Drop for GpuMonitor {
        fn drop(&mut self) {
            unsafe { PdhCloseQuery(self.consulta) };
        }
    }

    /// Valores actuales de todas las instancias de un contador.
    fn muestras(contador: Option<PDH_HCOUNTER>) -> Vec<(String, f64)> {
        let Some(contador) = contador else {
            return Vec::new();
        };
        unsafe {
            let (mut bytes, mut cuantos) = (0u32, 0u32);
            PdhGetFormattedCounterArrayW(contador, PDH_FMT_DOUBLE, &mut bytes, &mut cuantos, None);
            if bytes == 0 {
                return Vec::new();
            }
            // Windows escribe los elementos y, a continuación, sus nombres. Se
            // reserva en elementos completos para respetar la alineación.
            let tam = size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            let mut buf =
                vec![PDH_FMT_COUNTERVALUE_ITEM_W::default(); (bytes as usize).div_ceil(tam)];
            if PdhGetFormattedCounterArrayW(
                contador,
                PDH_FMT_DOUBLE,
                &mut bytes,
                &mut cuantos,
                Some(buf.as_mut_ptr()),
            ) != 0
            {
                return Vec::new();
            }
            buf.iter()
                .take(cuantos as usize)
                // 0 y 1: dato válido (sin cambios / nuevo).
                .filter(|i| i.FmtValue.CStatus <= 1 && !i.szName.is_null())
                .map(|i| {
                    (
                        i.szName.to_string().unwrap_or_default(),
                        i.FmtValue.Anonymous.doubleValue,
                    )
                })
                .collect()
        }
    }
}

#[cfg(not(windows))]
pub struct GpuMonitor;

#[cfg(not(windows))]
impl GpuMonitor {
    pub fn nuevo() -> Option<Self> {
        None
    }

    pub fn leer(&mut self) -> GpuStats {
        GpuStats::default()
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn m(i: &str, v: f64) -> (String, f64) {
        (i.to_string(), v)
    }

    #[test]
    fn el_uso_es_el_del_motor_mas_ocupado() {
        let luid = etiqueta_luid(0, 0xC5E1);
        let datos = [
            m(
                "pid_10_luid_0x00000000_0x0000C5E1_phys_0_eng_0_engtype_3D",
                40.0,
            ),
            m(
                "pid_20_luid_0x00000000_0x0000C5E1_phys_0_eng_0_engtype_3D",
                15.0,
            ),
            m(
                "pid_10_luid_0x00000000_0x0000C5E1_phys_0_eng_3_engtype_VideoDecode",
                50.0,
            ),
            m(
                "pid_10_luid_0x00000000_0x0000AAAA_phys_0_eng_0_engtype_3D",
                99.0,
            ),
        ];
        // 3D = 40 + 15; no se suma el video ni cuenta la otra GPU.
        assert_eq!(uso_gpu(&datos, &luid), 55.0);
    }

    #[test]
    fn la_vram_es_solo_la_de_esta_gpu() {
        let luid = etiqueta_luid(0, 0xC5E1);
        let datos = [
            m("luid_0x00000000_0x0000C5E1_phys_0", 3e9),
            m("luid_0x00000000_0x0000AAAA_phys_0", 1e9),
        ];
        assert_eq!(vram_usada(&datos, &luid), 3_000_000_000);
    }

    #[test]
    fn sin_datos_no_falla() {
        assert_eq!(uso_gpu(&[], "luid_"), 0.0);
    }
}
