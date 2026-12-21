//! Limpieza de memoria RAM y de espacio en disco.
//!
//! - RAM: pide a Windows que retire de cada programa la memoria que tiene
//!   cargada; cada uno recupera la que siga usando. No cierra nada.
//! - Disco: borra archivos temporales y cachés que Windows y los programas
//!   vuelven a crear solos. Lo reciente o en uso se salta sin error.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::sistema::{carpeta_windows, es_admin};

/// Lo más nuevo que esto no se toca en las carpetas temporales: podría ser de un
/// instalador a medias o de un programa abierto.
const EDAD_MINIMA: Duration = Duration::from_secs(24 * 60 * 60);

/// Qué se borra dentro de una carpeta.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Regla {
    /// Todo el contenido.
    Todo,
    /// Cada elemento de la raíz se borra entero, o se deja entero si algo de
    /// adentro es reciente o está en uso.
    Temporales,
    /// Solo `thumbcache_*` e `iconcache_*` en la raíz.
    Miniaturas,
}

#[derive(Clone, Debug)]
pub enum Origen {
    Carpetas(Vec<PathBuf>, Regla),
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
    /// Si es falso, no se puede limpiar (falta permiso de administrador).
    pub disponible: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Resultado {
    pub bytes: u64,
    pub archivos: u64,
    pub omitidos: u64,
    pub errores: Vec<String>,
}

// ---------- RAM ----------

/// Devuelve cuánta RAM se liberó (en bytes).
pub fn liberar_ram() -> u64 {
    #[cfg(windows)]
    {
        use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System, UpdateKind};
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
            ProcessRefreshKind::nothing().with_exe(UpdateKind::Always),
        );
        for (pid, p) in sys.processes() {
            // A un juego abierto le causaría tirones mientras recupera su memoria.
            if p.exe()
                .is_some_and(|e| crate::modo_juego::es_juego(&e.to_string_lossy()))
            {
                continue;
            }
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
        std::thread::sleep(Duration::from_millis(800));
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

/// La carpeta temporal del usuario, solo si de verdad lo parece: una variable
/// TEMP mal puesta (`C:\`, el Escritorio…) no debe acabar en un borrado.
fn temporal_segura(ruta: PathBuf) -> Option<PathBuf> {
    let es_temp = ruta.components().skip(1).any(|c| {
        let c = c.as_os_str().to_string_lossy().to_lowercase();
        c == "temp" || c == "tmp"
    });
    (ruta.is_absolute() && es_temp).then_some(ruta)
}

/// Mide cuánto se puede liberar. Tarda unos segundos (se llama desde un hilo).
pub fn analizar() -> Vec<Categoria> {
    let admin = es_admin();
    let windows = carpeta_windows();
    let mut v = Vec::new();

    let mut agregar = |titulo: &str,
                       detalle: &str,
                       rutas: Vec<PathBuf>,
                       regla: Regla,
                       marcada: bool,
                       disponible: bool| {
        let rutas: Vec<PathBuf> = rutas.into_iter().filter(|r| r.is_dir()).collect();
        if rutas.is_empty() {
            return;
        }
        let mut r = Resultado::default();
        for ruta in &rutas {
            procesar(ruta, regla, false, &mut r);
        }
        v.push(Categoria {
            titulo: titulo.into(),
            detalle: if disponible {
                detalle.into()
            } else {
                "Requiere abrir como administrador".into()
            },
            origen: Origen::Carpetas(rutas, regla),
            bytes: r.bytes,
            archivos: r.archivos,
            marcada: marcada && disponible && r.bytes > 0,
            disponible,
        });
    };

    agregar(
        "Archivos temporales",
        "Restos de instaladores y programas, de más de un día",
        env("TEMP").and_then(temporal_segura).into_iter().collect(),
        Regla::Temporales,
        true,
        true,
    );
    agregar(
        "Temporales de Windows",
        "Carpeta Temp del sistema, de más de un día",
        vec![windows.join("Temp")],
        Regla::Temporales,
        true,
        admin,
    );
    agregar(
        "Descargas de Windows Update",
        "Si hay una actualización pendiente, Windows la bajará otra vez",
        vec![windows.join("SoftwareDistribution").join("Download")],
        Regla::Temporales,
        false,
        admin,
    );
    if let Some(l) = env("LOCALAPPDATA") {
        let win = l.join("Microsoft").join("Windows");
        agregar(
            "Informes de errores",
            "Volcados de programas que se cerraron inesperadamente",
            vec![
                l.join("CrashDumps"),
                win.join("WER").join("ReportArchive"),
                win.join("WER").join("ReportQueue"),
            ],
            Regla::Todo,
            true,
            true,
        );
        agregar(
            "Miniaturas de imágenes",
            "Windows las vuelve a crear; las que esté usando se quedan",
            vec![win.join("Explorer")],
            Regla::Miniaturas,
            false,
            true,
        );
        let amd = l.join("AMD");
        agregar(
            "Caché de sombreadores (DirectX y AMD)",
            "Solo si ves fallos gráficos: los juegos tendrán tirones la primera vez",
            vec![
                l.join("D3DSCache"),
                amd.join("DxCache"),
                amd.join("DxcCache"),
                amd.join("GLCache"),
                amd.join("VkCache"),
            ],
            Regla::Todo,
            false,
            true,
        );
    }

    if let Some((bytes, archivos)) = papelera() {
        v.push(Categoria {
            titulo: "Papelera de reciclaje".into(),
            detalle: "Se vacía por completo y no se puede recuperar".into(),
            origen: Origen::Papelera,
            bytes,
            archivos,
            // Son archivos del usuario: vaciarla es siempre decisión suya.
            marcada: false,
            disponible: true,
        });
    }
    v
}

/// Borra lo marcado.
pub fn limpiar(categorias: &[Categoria]) -> Resultado {
    let mut r = Resultado::default();
    for c in categorias.iter().filter(|c| c.marcada && c.disponible) {
        match &c.origen {
            Origen::Carpetas(rutas, regla) => {
                for ruta in rutas {
                    procesar(ruta, *regla, true, &mut r);
                }
            }
            Origen::Papelera => {
                if vaciar_papelera() {
                    r.bytes += c.bytes;
                    r.archivos += c.archivos;
                } else {
                    r.errores.push("No se pudo vaciar la papelera".into());
                }
            }
        }
    }
    r
}

/// Aplica la regla al contenido de `ruta` (nunca a la carpeta misma). Con
/// `borrar` lo elimina; sin él solo suma lo que se podría liberar.
fn procesar(ruta: &Path, regla: Regla, borrar: bool, r: &mut Resultado) {
    let Ok(entradas) = fs::read_dir(ruta) else {
        return;
    };
    for e in entradas.flatten() {
        let p = e.path();
        let Ok(m) = fs::symlink_metadata(&p) else {
            continue;
        };
        if m.is_symlink() {
            continue; // apunta a otra parte: ni se sigue ni se borra
        }
        match regla {
            Regla::Todo => quitar(&p, &m, borrar, r),
            Regla::Miniaturas => {
                let n = e.file_name().to_string_lossy().to_lowercase();
                if m.is_file() && (n.starts_with("thumbcache_") || n.starts_with("iconcache_")) {
                    quitar(&p, &m, borrar, r);
                }
            }
            Regla::Temporales => {
                if tiene_algo_reciente(&p, &m) || (borrar && en_uso(&p, &m)) {
                    r.omitidos += 1;
                } else {
                    quitar(&p, &m, borrar, r);
                }
            }
        }
    }
}

/// Se mira también la fecha de creación: al descomprimir, los archivos conservan
/// la fecha original y uno recién copiado parecería tener años.
fn reciente(m: &fs::Metadata) -> bool {
    let vieja = |t: std::io::Result<SystemTime>| {
        t.is_ok_and(|t| {
            SystemTime::now()
                .duration_since(t)
                .is_ok_and(|d| d >= EDAD_MINIMA)
        })
    };
    !(vieja(m.modified()) && (m.created().is_err() || vieja(m.created())))
}

fn tiene_algo_reciente(p: &Path, m: &fs::Metadata) -> bool {
    if reciente(m) {
        return true;
    }
    if !m.is_dir() {
        return false;
    }
    // Si no se puede leer por dentro, se trata como reciente y se deja.
    let Ok(entradas) = fs::read_dir(p) else {
        return true;
    };
    entradas.flatten().any(|e| {
        fs::symlink_metadata(e.path()).map_or(true, |m| {
            !m.is_symlink() && tiene_algo_reciente(&e.path(), &m)
        })
    })
}

/// Verdadero si algún programa tiene abierto un archivo de la carpeta. Sirve para
/// no dejarle a un programa su carpeta temporal a medias.
fn en_uso(p: &Path, m: &fs::Metadata) -> bool {
    if m.is_symlink() {
        return false;
    }
    if m.is_dir() {
        let Ok(entradas) = fs::read_dir(p) else {
            return true;
        };
        return entradas
            .flatten()
            .any(|e| fs::symlink_metadata(e.path()).map_or(true, |m| en_uso(&e.path(), &m)));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Abrirlo en exclusiva falla si otro lo tiene abierto o es un programa o
        // DLL en ejecución. No cambia el contenido ni las fechas.
        fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(p)
            .is_err()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Borra (o solo mide) un archivo, o una carpeta con todo su contenido.
fn quitar(p: &Path, m: &fs::Metadata, borrar: bool, r: &mut Resultado) {
    if m.is_symlink() {
        if borrar {
            // Se quita el acceso, no aquello a lo que apunta.
            let _ = fs::remove_file(p).or_else(|_| fs::remove_dir(p));
        }
        return;
    }
    if m.is_dir() {
        for e in fs::read_dir(p).into_iter().flatten().flatten() {
            if let Ok(m) = fs::symlink_metadata(e.path()) {
                quitar(&e.path(), &m, borrar, r);
            }
        }
        if borrar {
            let _ = fs::remove_dir(p); // solo si quedó vacía
        }
        return;
    }
    if !borrar || fs::remove_file(p).is_ok() {
        r.bytes += m.len();
        r.archivos += 1;
    } else {
        r.omitidos += 1; // en uso: se deja
    }
}

// ---------- Papelera ----------

/// Bytes y número de elementos en la papelera.
fn papelera() -> Option<(u64, u64)> {
    #[cfg(windows)]
    unsafe {
        use windows::core::PCWSTR;
        use windows::Win32::UI::Shell::{SHQueryRecycleBinW, SHQUERYRBINFO};
        let mut info = SHQUERYRBINFO {
            cbSize: size_of::<SHQUERYRBINFO>() as u32,
            ..Default::default()
        };
        SHQueryRecycleBinW(PCWSTR::null(), &mut info).ok()?;
        Some((info.i64Size.max(0) as u64, info.i64NumItems.max(0) as u64))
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
        use windows::Win32::UI::Shell::{
            SHEmptyRecycleBinW, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND,
        };
        SHEmptyRecycleBinW(
            None,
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

#[cfg(test)]
mod pruebas {
    use super::*;

    struct Carpeta(PathBuf);

    impl Carpeta {
        fn nueva(nombre: &str) -> Self {
            let c = std::env::temp_dir().join(format!("opt-{nombre}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&c);
            fs::create_dir_all(&c).unwrap();
            Self(c)
        }

        fn archivo(&self, ruta: &str) -> PathBuf {
            let p = self.0.join(ruta);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, [0u8; 100]).unwrap();
            p
        }
    }

    impl Drop for Carpeta {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn un_archivo_recien_descomprimido_no_se_borra() {
        let c = Carpeta::nueva("reciente");
        // Modificado hace años pero creado ahora, como al extraer un instalador.
        let p = c.archivo("instalador/datos.bin");
        let viejo = SystemTime::now() - Duration::from_secs(3 * 365 * 86400);
        fs::File::options()
            .write(true)
            .open(&p)
            .unwrap()
            .set_modified(viejo)
            .unwrap();
        let mut r = Resultado::default();
        procesar(&c.0, Regla::Temporales, true, &mut r);
        assert!(p.exists());
        assert_eq!((r.bytes, r.omitidos), (0, 1));
    }

    #[test]
    fn medir_no_borra_y_borrar_libera_lo_medido() {
        let c = Carpeta::nueva("todo");
        c.archivo("a.dmp");
        c.archivo("sub/b.dmp");
        let mut medido = Resultado::default();
        procesar(&c.0, Regla::Todo, false, &mut medido);
        assert_eq!((medido.bytes, medido.archivos), (200, 2));
        assert!(c.0.join("sub/b.dmp").exists());

        let mut borrado = Resultado::default();
        procesar(&c.0, Regla::Todo, true, &mut borrado);
        assert_eq!(borrado.bytes, medido.bytes);
        assert!(c.0.exists() && fs::read_dir(&c.0).unwrap().next().is_none());
    }

    #[test]
    fn miniaturas_deja_lo_demas() {
        let c = Carpeta::nueva("mini");
        let mini = c.archivo("thumbcache_96.db");
        let otro = c.archivo("ajustes.dat");
        let dentro = c.archivo("sub/thumbcache_1.db");
        procesar(&c.0, Regla::Miniaturas, true, &mut Resultado::default());
        assert!(!mini.exists() && otro.exists() && dentro.exists());
    }

    #[cfg(windows)]
    #[test]
    fn detecta_la_carpeta_de_un_programa_abierto() {
        let c = Carpeta::nueva("uso");
        c.archivo("app/a.dll");
        let b = c.archivo("app/sub/b.dll");
        let app = c.0.join("app");
        let m = fs::symlink_metadata(&app).unwrap();
        let abierto = fs::File::open(&b).unwrap();
        assert!(en_uso(&app, &m));
        drop(abierto);
        assert!(!en_uso(&app, &m));
        // El ejecutable de esta misma prueba está en marcha.
        let yo = std::env::current_exe().unwrap();
        assert!(en_uso(&yo, &fs::symlink_metadata(&yo).unwrap()));
    }

    #[test]
    fn temp_mal_configurada_se_rechaza() {
        let raiz = if cfg!(windows) { "C:\\" } else { "/" };
        let r = PathBuf::from(raiz);
        assert!(temporal_segura(r.clone()).is_none());
        assert!(temporal_segura(r.join("Users").join("a").join("Desktop")).is_none());
        assert!(temporal_segura(r.join("Users").join("a").join("Temp")).is_some());
        assert!(temporal_segura(PathBuf::from("Temp")).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn no_sigue_enlaces() {
        let c = Carpeta::nueva("enlace");
        let fuera = Carpeta::nueva("fuera");
        let importante = fuera.archivo("foto.jpg");
        fs::create_dir(c.0.join("sub")).unwrap();
        std::os::unix::fs::symlink(&fuera.0, c.0.join("sub/enlace")).unwrap();
        procesar(&c.0, Regla::Todo, true, &mut Resultado::default());
        assert!(importante.exists() && !c.0.join("sub").exists());
    }
}
