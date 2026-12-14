//! Limpieza de memoria RAM y de espacio en disco.
//!
//! - RAM: pide a cada programa del usuario que devuelva la memoria que no está
//!   usando (lo mismo que hace Windows cuando falta memoria). No cierra nada.
//! - Disco: borra archivos temporales y cachés que Windows y los programas
//!   vuelven a crear solos. Los archivos en uso se saltan sin error.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Archivos más nuevos que esto no se tocan en carpetas temporales
/// (podrían estar en uso por un instalador o programa abierto).
const EDAD_MINIMA: Duration = Duration::from_secs(60 * 60);

#[derive(Clone, Debug)]
pub enum Origen {
    Carpetas(Vec<PathBuf>),
    Papelera,
}

#[derive(Clone, Debug)]
pub struct Categoria {
    pub titulo: String,
    pub detalle: String,
    pub origen: Origen,
    pub bytes: u64,
    pub archivos: u64,
    pub marcada: bool,
    /// Si es falso, no se puede limpiar (p. ej. falta permiso de administrador).
    pub disponible: bool,
    /// Respetar archivos recientes (carpetas temporales).
    pub solo_viejos: bool,
    /// Solo archivos thumbcache_/iconcache_ en la raíz de la carpeta.
    pub solo_miniaturas: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Resultado {
    pub bytes: u64,
    pub archivos: u64,
    pub omitidos: u64,
}

// ---------- RAM ----------

/// Devuelve cuánta RAM se liberó (en bytes).
pub fn liberar_ram() -> u64 {
    #[cfg(windows)]
    {
        use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System};
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::ProcessStatus::K32EmptyWorkingSet;
        use windows::Win32::System::Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA,
        };

        let Ok(mut sys) = System::new_with_specifics(RefreshKind::nothing()) else {
            return 0;
        };
        sys.refresh_memory();
        let antes = sys.used_memory();
        sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing(),
        );
        for pid in sys.processes().keys() {
            unsafe {
                if let Ok(h) = OpenProcess(
                    PROCESS_SET_QUOTA | PROCESS_QUERY_LIMITED_INFORMATION,
                    false,
                    pid.as_u32(),
                ) {
                    let _ = K32EmptyWorkingSet(h);
                    let _ = CloseHandle(h);
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(800));
        sys.refresh_memory();
        antes.saturating_sub(sys.used_memory())
    }
    #[cfg(not(windows))]
    {
        0
    }
}

// ---------- Disco ----------

fn env(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).map(PathBuf::from)
}

pub fn es_admin() -> bool {
    #[cfg(windows)]
    unsafe {
        windows::Win32::UI::Shell::IsUserAnAdmin().as_bool()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Mide cuánto se puede liberar. Tarda unos segundos (se llama desde un hilo).
pub fn analizar() -> Vec<Categoria> {
    let admin = es_admin();
    let local = env("LOCALAPPDATA");
    let windir = env("SystemRoot").or_else(|| env("windir"));
    let mut v = Vec::new();

    let mut agregar =
        |titulo: &str, detalle: &str, rutas: Vec<PathBuf>, marcada: bool, disponible: bool| {
            let rutas: Vec<PathBuf> = rutas.into_iter().filter(|r| r.is_dir()).collect();
            if rutas.is_empty() {
                return;
            }
            let solo_viejos = titulo.contains("emporales");
            let solo_miniaturas = titulo.starts_with("Miniaturas");
            let mut r = Resultado::default();
            for ruta in &rutas {
                recorrer(ruta, solo_viejos, solo_miniaturas, false, &mut r);
            }
            let (bytes, archivos) = (r.bytes, r.archivos);
            v.push(Categoria {
                titulo: titulo.into(),
                detalle: detalle.into(),
                origen: Origen::Carpetas(rutas),
                bytes,
                archivos,
                marcada: marcada && disponible && bytes > 0,
                disponible,
                solo_viejos,
                solo_miniaturas,
            });
        };

    agregar(
        "Archivos temporales",
        "Restos de instaladores y programas",
        env("TEMP").into_iter().collect(),
        true,
        true,
    );
    if let Some(w) = &windir {
        agregar(
            "Temporales de Windows",
            if admin {
                "Carpeta Temp del sistema"
            } else {
                "Requiere abrir como administrador"
            },
            vec![w.join("Temp")],
            true,
            admin,
        );
        agregar(
            "Descargas de Windows Update",
            if admin {
                "Actualizaciones ya instaladas"
            } else {
                "Requiere abrir como administrador"
            },
            vec![w.join("SoftwareDistribution").join("Download")],
            true,
            admin,
        );
    }
    if let Some(l) = &local {
        agregar(
            "Informes de errores",
            "Volcados de programas que se cerraron inesperadamente",
            vec![
                l.join("CrashDumps"),
                l.join("Microsoft")
                    .join("Windows")
                    .join("WER")
                    .join("ReportArchive"),
                l.join("Microsoft")
                    .join("Windows")
                    .join("WER")
                    .join("ReportQueue"),
            ],
            true,
            true,
        );
        agregar(
            "Miniaturas de imágenes",
            "Windows las vuelve a crear al abrir carpetas",
            vec![l.join("Microsoft").join("Windows").join("Explorer")],
            false,
            true,
        );
        agregar(
            "Caché de sombreadores (DirectX y AMD)",
            "Solo si ves fallos gráficos: los juegos tendrán tirones la primera vez",
            vec![
                l.join("D3DSCache"),
                l.join("AMD").join("DxCache"),
                l.join("AMD").join("DxcCache"),
                l.join("AMD").join("GLCache"),
                l.join("AMD").join("VkCache"),
            ],
            false,
            true,
        );
    }

    if let Some(bytes) = papelera_bytes() {
        v.push(Categoria {
            titulo: "Papelera de reciclaje".into(),
            detalle: "Se vacía por completo".into(),
            origen: Origen::Papelera,
            bytes,
            archivos: 0,
            marcada: bytes > 0,
            disponible: true,
            solo_viejos: false,
            solo_miniaturas: false,
        });
    }
    v
}

/// Borra lo marcado.
pub fn limpiar(categorias: &[Categoria]) -> Resultado {
    let mut r = Resultado::default();
    for c in categorias.iter().filter(|c| c.marcada && c.disponible) {
        match &c.origen {
            Origen::Carpetas(rutas) => {
                for ruta in rutas {
                    recorrer(ruta, c.solo_viejos, c.solo_miniaturas, true, &mut r);
                }
            }
            Origen::Papelera => {
                if vaciar_papelera() {
                    r.bytes += c.bytes;
                }
            }
        }
    }
    r
}

fn reciente(m: &fs::Metadata) -> bool {
    m.modified()
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .map(|d| d < EDAD_MINIMA)
        .unwrap_or(true)
}

/// Recorre el contenido de `ruta` (no la carpeta misma). Con `borrar` lo
/// elimina; sin él solo suma lo que se podría liberar. No sigue accesos directos.
fn recorrer(
    ruta: &Path,
    solo_viejos: bool,
    solo_miniaturas: bool,
    borrar: bool,
    r: &mut Resultado,
) {
    let Ok(entradas) = fs::read_dir(ruta) else {
        return;
    };
    for e in entradas.flatten() {
        let p = e.path();
        let Ok(m) = fs::symlink_metadata(&p) else {
            continue;
        };
        if m.is_symlink() {
            continue;
        }
        if m.is_dir() {
            if solo_miniaturas {
                continue;
            }
            recorrer(&p, solo_viejos, false, borrar, r);
            if borrar {
                let _ = fs::remove_dir(&p); // solo si quedó vacía
            }
            continue;
        }
        if solo_miniaturas {
            let nombre = e.file_name().to_string_lossy().to_ascii_lowercase();
            if !(nombre.starts_with("thumbcache_") || nombre.starts_with("iconcache_")) {
                continue;
            }
        }
        if solo_viejos && reciente(&m) {
            r.omitidos += 1;
            continue;
        }
        if !borrar || fs::remove_file(&p).is_ok() {
            r.bytes += m.len();
            r.archivos += 1;
        } else {
            r.omitidos += 1; // en uso: se deja
        }
    }
}

// ---------- Papelera ----------

fn papelera_bytes() -> Option<u64> {
    #[cfg(windows)]
    unsafe {
        use windows::core::PCWSTR;
        use windows::Win32::UI::Shell::{SHQueryRecycleBinW, SHQUERYRBINFO};
        let mut info = SHQUERYRBINFO {
            cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
            ..Default::default()
        };
        SHQueryRecycleBinW(PCWSTR::null(), &mut info).ok()?;
        Some(info.i64Size.max(0) as u64)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

fn vaciar_papelera() -> bool {
    #[cfg(windows)]
    unsafe {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::Shell::{
            SHEmptyRecycleBinW, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND,
        };
        SHEmptyRecycleBinW(
            Some(HWND::default()),
            PCWSTR::null(),
            SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND,
        )
        .is_ok()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Vuelve a abrir la app pidiendo permisos de administrador.
/// Devuelve true si se lanzó (entonces esta ventana debe cerrarse).
pub fn reabrir_como_admin() -> bool {
    #[cfg(windows)]
    unsafe {
        use windows::core::{w, HSTRING, PCWSTR};
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let Ok(exe) = std::env::current_exe() else {
            return false;
        };
        let exe = HSTRING::from(exe.as_os_str());
        let r = ShellExecuteW(
            None,
            w!("runas"),
            &exe,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
        r.0 as isize > 32
    }
    #[cfg(not(windows))]
    {
        false
    }
}
