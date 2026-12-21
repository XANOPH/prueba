//! Modo juego: analiza qué está corriendo, propone un plan y lo aplica.
//!
//! Reglas de seguridad:
//! - Nunca se tocan procesos de Windows, drivers, antivirus ni juegos.
//! - Solo se consideran procesos del usuario actual (no de SYSTEM).
//! - A cada programa se le pide que se cierre. Si sigue con una ventana abierta
//!   (por ejemplo, preguntando si guardar) se deja como está: nunca se fuerza,
//!   para no perder trabajo. Solo se terminan los que quedan sin ventana.
//! - Lo necesario para deshacer se guarda en disco antes de cambiar nada, así
//!   que se puede restaurar aunque se cierre la app o se reinicie el PC.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System, UpdateKind};

use crate::sistema::{self, carpeta_windows, herramienta, salida};

/// Procesos que nunca se proponen (en minúsculas, sin ".exe").
const PROTEGIDOS: &[&str] = &[
    // Windows
    "system",
    "idle",
    "registry",
    "smss",
    "csrss",
    "wininit",
    "winlogon",
    "services",
    "lsass",
    "svchost",
    "dwm",
    "explorer",
    "fontdrvhost",
    "sihost",
    "ctfmon",
    "conhost",
    "taskhostw",
    "runtimebroker",
    "startmenuexperiencehost",
    "shellexperiencehost",
    "searchhost",
    "searchindexer",
    "textinputhost",
    "audiodg",
    "spoolsv",
    "dllhost",
    "taskmgr",
    "applicationframehost",
    "systemsettings",
    "lockapp",
    "securityhealthsystray",
    "securityhealthservice",
    "msmpeng",
    "nissrv",
    "smartscreen",
    "wudfhost",
    "dashost",
    "memory compression",
    "secure system",
    "lsaiso",
    "msedgewebview2",
    "openconsole",
    "windowsterminal",
    "cmd",
    "powershell",
    "pwsh",
    "useroobebroker",
    "crossdeviceresume",
    "widgetservice",
    // AMD (drivers, Adrenalin y su overlay)
    "amdrsserv",
    "amdrssrcext",
    "radeonsoftware",
    "amdow",
    "atieclxx",
    "atiesrxx",
    "amdfendrsr",
    "cncmd",
    "amdppkgsvc",
    // Lanzadores de juegos: el juego los necesita
    "steam",
    "steamwebhelper",
    "steamservice",
    "epicgameslauncher",
    "epicwebhelper",
    "battle.net",
    "agent",
    "riotclientservices",
    "riotclientux",
    "riotclientcrashhandler",
    "vgc",
    "vgtray",
    "eadesktop",
    "eabackgroundservice",
    "ubisoftconnect",
    "upc",
    "galaxyclient",
    "xboxpcapp",
    "gamingservices",
    "gamebar",
    "gamebarftserver",
    "minecraft",
    "javaw",
    "curseforge",
    "origin",
    "ealauncher",
    "ubisoftgamelauncher",
    "rockstarservice",
    "socialclubhelper",
    "playnite.desktopapp",
    "playnite.fullscreenapp",
    // Antivirus
    "avastui",
    "avgui",
    "avp",
    "avpui",
    "bdagent",
    "mbam",
    "mbamtray",
    "egui", // ESET
    // Audio, ratón y teclado: sin ellos se pierden perfiles o efectos
    "rtkauduservice64",
    "rtkngui64",
    "voicemeeter",
    "voicemeeterpro",
];

/// Programas en segundo plano que casi nunca hacen falta al jugar: se marcan por defecto.
const RECOMENDADOS: &[(&str, &str)] = &[
    ("onedrive", "Sincronización de OneDrive"),
    ("dropbox", "Sincronización de Dropbox"),
    ("googledrivefs", "Sincronización de Google Drive"),
    ("icloudservices", "iCloud"),
    ("ms-teams", "Microsoft Teams"),
    ("teams", "Microsoft Teams"),
    ("skype", "Skype"),
    ("phoneexperiencehost", "Vínculo móvil"),
    ("yourphone", "Vínculo móvil"),
    ("widgets", "Widgets de Windows"),
    ("creative cloud", "Adobe Creative Cloud"),
    ("adobe desktop service", "Adobe Creative Cloud"),
    ("cclibrary", "Adobe Creative Cloud"),
    ("adobeipcbroker", "Adobe Creative Cloud"),
    ("acrotray", "Adobe Acrobat"),
    ("cortana", "Cortana"),
    ("copilot", "Copilot"),
    ("msedge", "Microsoft Edge"),
    ("outlook", "Outlook"),
    ("olk", "Outlook"),
    ("whatsapp", "WhatsApp"),
    ("telegram", "Telegram"),
];

/// Programas que mucha gente usa mientras juega: se proponen sin marcar.
const OPCIONALES: &[(&str, &str)] = &[
    ("chrome", "Google Chrome"),
    ("firefox", "Firefox"),
    ("opera", "Opera"),
    ("opera_gx", "Opera GX"),
    ("brave", "Brave"),
    ("discord", "Discord"),
    ("spotify", "Spotify"),
    ("obs64", "OBS"),
    ("medal", "Medal (grabación)"),
    ("lghub", "Logitech G HUB (perfiles del ratón y teclado)"),
    ("wallpaper32", "Wallpaper Engine"),
    ("wallpaper64", "Wallpaper Engine"),
    ("code", "Visual Studio Code"),
];

/// Windows los vuelve a abrir solo cuando hacen falta; reabrirlos mostraría una
/// ventana que el usuario no tenía.
const NO_REABRIR: &[&str] = &["widgets", "phoneexperiencehost", "yourphone", "cortana"];

/// Carpetas donde se instalan juegos: lo que corre desde ahí es un juego abierto.
const CARPETAS_DE_JUEGOS: &[&str] = &[
    "\\steamapps\\common\\",
    "\\epic games\\",
    "\\riot games\\",
    "\\xboxgames\\",
    "\\ea games\\",
    "\\origin games\\",
    "\\gog games\\",
    "\\gog galaxy\\games\\",
    "\\ubisoft game launcher\\games\\",
    "\\rockstar games\\",
    "\\battle.net\\",
];

/// Argumentos que solo indican "ábrete en segundo plano"; son los únicos que se
/// repiten al reabrir un programa.
const ARGS_SEGUNDO_PLANO: &[&str] = &[
    "/background",
    "--background",
    "-background",
    "/startup",
    "--startup",
    "-silent",
    "--silent",
    "--hidden",
    "--start-minimized",
    "--no-startup-window",
];

/// Uso mínimo para proponer un programa desconocido.
const MIN_MB_DESCONOCIDO: u64 = 150;

/// Tiempo que tienen los programas para cerrarse por su cuenta.
const ESPERA_CIERRE: Duration = Duration::from_secs(5);

#[derive(Clone, Debug)]
pub enum Tipo {
    Cerrar { clave: String },
    PlanEnergia,
    ModoJuegoWindows,
}

#[derive(Clone, Debug)]
pub struct Accion {
    pub tipo: Tipo,
    pub titulo: String,
    pub detalle: String,
    pub memoria: u64,
    pub marcada: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub acciones: Vec<Accion>,
}

impl Plan {
    pub fn memoria_marcada(&self) -> u64 {
        self.acciones
            .iter()
            .filter(|a| a.marcada)
            .map(|a| a.memoria)
            .sum()
    }
}

/// Cómo volver a abrir un programa cerrado.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Programa {
    pub clave: String,
    pub nombre: String,
    pub exe: PathBuf,
    pub args: Vec<String>,
    /// Identificador de las apps de la Microsoft Store; no se abren por su ruta.
    pub id_store: Option<String>,
}

/// Lo necesario para deshacer el modo juego.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Restaurar {
    pub plan_energia_anterior: Option<String>,
    /// Plan que hubo que crear porque Windows no lo traía; se borra al restaurar.
    pub plan_energia_creado: Option<String>,
    pub cerrados: Vec<Programa>,
    pub memoria_liberada: u64,
    pub errores: Vec<String>,
}

// ---------- Procesos ----------

fn clave(nombre: &str) -> String {
    let n = nombre.to_lowercase();
    n.strip_suffix(".exe").unwrap_or(&n).to_string()
}

fn bonito(nombre: &str) -> String {
    let n = nombre.strip_suffix(".exe").unwrap_or(nombre);
    n.strip_suffix(".EXE").unwrap_or(n).to_string()
}

fn conocido(lista: &'static [(&'static str, &'static str)], clave: &str) -> Option<&'static str> {
    lista.iter().find(|(n, _)| *n == clave).map(|(_, d)| *d)
}

pub fn es_juego(ruta: &str) -> bool {
    let ruta = ruta.to_lowercase();
    CARPETAS_DE_JUEGOS.iter().any(|c| ruta.contains(c))
}

/// Verdadero si el programa no se debe proponer ni cerrar jamás.
fn intocable(clave: &str, ruta: &str, windows: &str) -> bool {
    if clave.is_empty() || PROTEGIDOS.contains(&clave) || clave.starts_with("optimizador") {
        return true;
    }
    let ruta = ruta.to_lowercase();
    let windows = format!("{}\\", windows.to_lowercase().trim_end_matches('\\'));
    if ruta.is_empty() || ruta.starts_with(&windows) {
        return true;
    }
    // Wallpaper Engine y similares se instalan con Steam pero no son juegos.
    es_juego(&ruta) && conocido(OPCIONALES, clave).is_none()
}

/// Descripción y si se marca por defecto; `None` si no vale la pena proponerlo.
fn clasificar(clave: &str, memoria: u64) -> Option<(String, bool)> {
    if let Some(d) = conocido(RECOMENDADOS, clave) {
        Some((d.to_string(), true))
    } else if let Some(d) = conocido(OPCIONALES, clave) {
        Some((format!("{d} · opcional, quizá lo uses al jugar"), false))
    } else if memoria / (1024 * 1024) >= MIN_MB_DESCONOCIDO {
        Some(("Programa abierto que usa bastante memoria".into(), false))
    } else {
        None
    }
}

struct Proceso {
    pid: u32,
    padre: Option<u32>,
    inicio: u64,
    exe: PathBuf,
    args: Vec<String>,
    memoria: u64,
}

struct Grupo {
    nombre: String,
    procesos: Vec<Proceso>,
}

impl Grupo {
    fn memoria(&self) -> u64 {
        self.procesos.iter().map(|p| p.memoria).sum()
    }

    /// El proceso que abrió a los demás (los navegadores tienen decenas).
    fn principal(&self) -> Option<&Proceso> {
        let pids: HashSet<u32> = self.procesos.iter().map(|p| p.pid).collect();
        self.procesos
            .iter()
            .min_by_key(|p| (p.padre.is_some_and(|x| pids.contains(&x)), p.inicio, p.pid))
    }

    fn programa(&self, clave: &str) -> Option<Programa> {
        let p = self.principal()?;
        Some(Programa {
            clave: clave.into(),
            nombre: self.nombre.clone(),
            exe: p.exe.clone(),
            args: args_segundo_plano(&p.args),
            id_store: ventanas::id_store(p.pid),
        })
    }
}

fn args_segundo_plano(args: &[String]) -> Vec<String> {
    args.iter()
        .filter(|a| ARGS_SEGUNDO_PLANO.contains(&a.to_lowercase().as_str()))
        .cloned()
        .collect()
}

/// Programas abiertos por el usuario actual que se podrían cerrar.
fn grupos() -> HashMap<String, Grupo> {
    let mut grupos: HashMap<String, Grupo> = HashMap::new();
    let Ok(mut sys) = System::new_with_specifics(RefreshKind::nothing()) else {
        return grupos;
    };
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .with_memory()
            .with_exe(UpdateKind::Always)
            .with_cmd(UpdateKind::Always)
            .with_user(UpdateKind::Always),
    );
    // Sin saber quién es el usuario actual no se propone nada.
    let Some(usuario) = sysinfo::get_current_pid()
        .ok()
        .and_then(|yo| sys.process(yo))
        .and_then(|p| p.user_id().cloned())
    else {
        return grupos;
    };
    let windows = carpeta_windows().to_string_lossy().to_string();
    let esta_app = std::env::current_exe().unwrap_or_default();

    for (pid, p) in sys.processes() {
        if p.thread_kind().is_some() || p.user_id() != Some(&usuario) {
            continue;
        }
        let nombre = p.name().to_string_lossy();
        let k = clave(&nombre);
        let exe = p.exe().map(Path::to_path_buf).unwrap_or_default();
        if exe == esta_app || intocable(&k, &exe.to_string_lossy(), &windows) {
            continue;
        }
        grupos
            .entry(k)
            .or_insert_with(|| Grupo {
                nombre: bonito(&nombre),
                procesos: Vec::new(),
            })
            .procesos
            .push(Proceso {
                pid: pid.as_u32(),
                padre: p.parent().map(|x| x.as_u32()),
                inicio: p.start_time(),
                exe,
                args: p
                    .cmd()
                    .iter()
                    .skip(1)
                    .map(|a| a.to_string_lossy().to_string())
                    .collect(),
                memoria: p.memory(),
            });
    }
    grupos
}

fn ram_usada() -> u64 {
    let Ok(mut sys) = System::new_with_specifics(RefreshKind::nothing()) else {
        return 0;
    };
    sys.refresh_memory();
    sys.used_memory()
}

// ---------- Analizar ----------

/// Revisa el sistema y arma el plan (se llama desde un hilo).
pub fn analizar() -> Plan {
    let mut acciones: Vec<Accion> = grupos()
        .into_iter()
        .filter_map(|(k, g)| {
            let memoria = g.memoria();
            let (detalle, marcada) = clasificar(&k, memoria)?;
            Some(Accion {
                titulo: format!("Cerrar {}", g.nombre),
                tipo: Tipo::Cerrar { clave: k },
                detalle,
                memoria,
                marcada,
            })
        })
        .collect();
    acciones.sort_by(|a, b| b.marcada.cmp(&a.marcada).then(b.memoria.cmp(&a.memoria)));

    if plan_energia_actual().is_some_and(|g| !PLANES_RAPIDOS.contains(&g.as_str())) {
        acciones.push(Accion {
            tipo: Tipo::PlanEnergia,
            titulo: "Plan de energía: Alto rendimiento".into(),
            detalle: "La CPU responde antes a los picos de carga; gasta algo más de luz".into(),
            memoria: 0,
            marcada: true,
        });
    }
    // Si el valor no existe, Windows ya lo tiene activado: no hay nada que hacer.
    if modo_juego_windows() == Some(0) {
        acciones.push(Accion {
            tipo: Tipo::ModoJuegoWindows,
            titulo: "Activar el Modo de juego de Windows".into(),
            detalle: "Está apagado. Quedará activado, como viene en Windows".into(),
            memoria: 0,
            marcada: true,
        });
    }
    Plan { acciones }
}

// ---------- Aplicar ----------

/// Aplica las acciones marcadas y devuelve cómo deshacerlas.
pub fn aplicar(plan: &Plan) -> Restaurar {
    aplicar_con(plan, &archivo_estado())
}

fn aplicar_con(plan: &Plan, archivo: &Path) -> Restaurar {
    let marcadas = || plan.acciones.iter().filter(|a| a.marcada);
    let quiere = |f: fn(&Tipo) -> bool| marcadas().any(|a| f(&a.tipo));
    let mut r = Restaurar::default();
    let antes = ram_usada();

    // Los procesos se vuelven a leer ahora: desde el análisis pudieron cambiar.
    let mut abiertos = grupos();
    let mut objetivos: Vec<(String, Grupo)> = Vec::new();
    for a in marcadas() {
        if let Tipo::Cerrar { clave } = &a.tipo {
            if let Some(g) = abiertos.remove(clave) {
                r.cerrados.extend(g.programa(clave));
                objetivos.push((clave.clone(), g));
            }
        }
    }
    let energia = quiere(|t| matches!(t, Tipo::PlanEnergia));
    if energia {
        r.plan_energia_anterior = plan_energia_actual();
    }
    // Se guarda antes de tocar nada. Si esto falla, no se podría deshacer.
    if let Err(e) = guardar(&r, archivo) {
        return Restaurar {
            errores: vec![format!(
                "No se cambió nada: no pude guardar cómo restaurarlo ({e})"
            )],
            ..Default::default()
        };
    }

    if energia {
        match activar_alto_rendimiento() {
            Some(creado) => r.plan_energia_creado = creado,
            None => {
                r.plan_energia_anterior = None;
                r.errores
                    .push("No se pudo cambiar el plan de energía".into());
            }
        }
    }
    if quiere(|t| matches!(t, Tipo::ModoJuegoWindows)) && !activar_modo_juego_windows() {
        r.errores
            .push("No se pudo activar el Modo de juego de Windows".into());
    }

    for (clave, motivo) in cerrar(&objetivos) {
        r.cerrados.retain(|p| p.clave != clave);
        r.errores.push(motivo);
    }
    if !r.cerrados.is_empty() {
        r.memoria_liberada = antes.saturating_sub(ram_usada());
    }
    if let Err(e) = guardar(&r, archivo) {
        r.errores
            .push(format!("Restaura antes de cerrar esta ventana ({e})"));
    }
    r
}

/// Cierra todos los programas a la vez. Devuelve los que siguen abiertos y por qué.
fn cerrar(objetivos: &[(String, Grupo)]) -> Vec<(String, String)> {
    if objetivos.is_empty() {
        return Vec::new();
    }
    let pids: HashSet<u32> = objetivos
        .iter()
        .flat_map(|(_, g)| g.procesos.iter().map(|p| p.pid))
        .collect();
    ventanas::pedir_cierre(&pids);

    let limite = Instant::now() + ESPERA_CIERRE;
    let mut quedan = grupos();
    while Instant::now() < limite && objetivos.iter().any(|(k, _)| quedan.contains_key(k)) {
        thread::sleep(Duration::from_millis(300));
        quedan = grupos();
    }

    // Con una ventana a la vista se respeta; los demás se terminan.
    let con_ventana = ventanas::pids_con_ventana();
    let mut respetados = HashSet::new();
    for (k, _) in objetivos {
        let Some(g) = quedan.get(k) else { continue };
        if g.procesos.iter().any(|p| con_ventana.contains(&p.pid)) {
            respetados.insert(k.clone());
        } else {
            for p in &g.procesos {
                ventanas::terminar(p.pid);
            }
        }
    }
    thread::sleep(Duration::from_millis(400));

    let quedan = grupos();
    objetivos
        .iter()
        .filter(|(k, _)| quedan.contains_key(k))
        .map(|(k, g)| {
            let motivo = if respetados.contains(k) {
                format!("{} sigue abierto: revisa si te pide guardar algo", g.nombre)
            } else {
                format!("No se pudo cerrar {}", g.nombre)
            };
            (k.clone(), motivo)
        })
        .collect()
}

// ---------- Restaurar ----------

/// Deshace lo aplicado. Con `reabrir` vuelve a abrir los programas cerrados.
/// Devuelve lo que no se pudo deshacer.
pub fn restaurar(r: &Restaurar, reabrir: bool) -> Vec<String> {
    restaurar_con(r, reabrir, &archivo_estado())
}

fn restaurar_con(r: &Restaurar, reabrir: bool, archivo: &Path) -> Vec<String> {
    let mut errores = Vec::new();
    if let Some(g) = &r.plan_energia_anterior {
        if !ok("powercfg.exe", &["/setactive", g]) {
            errores.push("No se pudo devolver el plan de energía anterior".into());
        } else if let Some(creado) = &r.plan_energia_creado {
            ok("powercfg.exe", &["/delete", creado]);
        }
    }
    if reabrir {
        let abiertos = grupos();
        for p in &r.cerrados {
            // Si el usuario ya lo abrió, no se abre otra vez.
            if NO_REABRIR.contains(&p.clave.as_str()) || abiertos.contains_key(&p.clave) {
                continue;
            }
            if !abrir_programa(p) {
                errores.push(format!("No se pudo volver a abrir {}", p.nombre));
            }
        }
    }
    let _ = fs::remove_file(archivo);
    errores
}

fn abrir_programa(p: &Programa) -> bool {
    let explorador = |arg: &std::ffi::OsStr| {
        Command::new(carpeta_windows().join("explorer.exe"))
            .arg(arg)
            .spawn()
            .is_ok()
    };
    if let Some(id) = &p.id_store {
        return explorador(format!("shell:AppsFolder\\{id}").as_ref());
    }
    if !p.exe.is_file() {
        return false;
    }
    if sistema::es_admin() {
        // A través del Explorador, para que no hereden permisos de administrador.
        return explorador(p.exe.as_os_str());
    }
    let mut c = Command::new(&p.exe);
    c.args(&p.args);
    if let Some(carpeta) = p.exe.parent() {
        c.current_dir(carpeta);
    }
    c.spawn().is_ok()
}

// ---------- Estado en disco ----------

fn archivo_estado() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Optimizador")
        .join("modo_juego.json")
}

fn guardar(r: &Restaurar, archivo: &Path) -> std::io::Result<()> {
    if let Some(c) = archivo.parent() {
        fs::create_dir_all(c)?;
    }
    // Primero a un archivo aparte: un corte de luz no deja el bueno a medias.
    let nuevo = archivo.with_extension("tmp");
    fs::write(&nuevo, serde_json::to_vec_pretty(r)?)?;
    fs::rename(&nuevo, archivo)
}

/// Modo juego que quedó activo la última vez que se cerró la app.
pub fn pendiente() -> Option<Restaurar> {
    cargar(&archivo_estado())
}

fn cargar(archivo: &Path) -> Option<Restaurar> {
    serde_json::from_slice(&fs::read(archivo).ok()?).ok()
}

// ---------- Plan de energía ----------

/// GUID del plan "Alto rendimiento" de Windows.
const ALTO_RENDIMIENTO: &str = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";

/// Planes con los que no hace falta cambiar nada.
const PLANES_RAPIDOS: &[&str] = &[
    ALTO_RENDIMIENTO,
    "e9a42b02-d5df-448d-aa00-03f14749eb61", // Máximo rendimiento
    "9935e61f-1661-40c5-ae2f-8495027d5d5d", // AMD Ryzen High Performance
];

/// Busca un GUID en la salida de powercfg, que está en el idioma de Windows:
/// "GUID del plan de energía: 381b4222-...  (Equilibrado)".
fn buscar_guid(salida: &str) -> Option<String> {
    salida
        .split_whitespace()
        .find(|t| {
            t.len() == 36
                && t.matches('-').count() == 4
                && t.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
        })
        .map(str::to_ascii_lowercase)
}

fn plan_energia_actual() -> Option<String> {
    buscar_guid(&salida("powercfg.exe", &["/getactivescheme"])?)
}

/// `None` si falló; `Some(Some(guid))` si hubo que crear el plan.
fn activar_alto_rendimiento() -> Option<Option<String>> {
    if ok("powercfg.exe", &["/setactive", ALTO_RENDIMIENTO]) {
        return Some(None);
    }
    // En algunos equipos el plan no viene: se crea una copia con otro GUID.
    let creado = buscar_guid(&salida(
        "powercfg.exe",
        &["/duplicatescheme", ALTO_RENDIMIENTO],
    )?)?;
    if ok("powercfg.exe", &["/setactive", &creado]) {
        return Some(Some(creado));
    }
    ok("powercfg.exe", &["/delete", &creado]);
    None
}

// ---------- Modo de juego de Windows ----------

const CLAVE_GAMEBAR: &str = "HKCU\\Software\\Microsoft\\GameBar";

fn modo_juego_windows() -> Option<u32> {
    let s = salida(
        "reg.exe",
        &["query", CLAVE_GAMEBAR, "/v", "AutoGameModeEnabled"],
    )?;
    let hex = s.split_whitespace().find_map(|t| t.strip_prefix("0x"))?;
    u32::from_str_radix(hex, 16).ok()
}

fn activar_modo_juego_windows() -> bool {
    ok(
        "reg.exe",
        &[
            "add",
            CLAVE_GAMEBAR,
            "/v",
            "AutoGameModeEnabled",
            "/t",
            "REG_DWORD",
            "/d",
            "1",
            "/f",
        ],
    )
}

fn ok(programa: &str, args: &[&str]) -> bool {
    herramienta(programa, args)
        .output()
        .is_ok_and(|o| o.status.success())
}

// ---------- Ventanas y procesos de Windows ----------

#[cfg(windows)]
mod ventanas {
    use std::collections::HashSet;
    use std::ffi::c_void;

    use windows::core::{BOOL, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, WPARAM};
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
    use windows::Win32::System::Threading::{
        OpenProcess, TerminateProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, PostMessageW,
        WM_CLOSE,
    };

    /// Todas las ventanas principales, con el proceso al que pertenecen.
    fn todas() -> Vec<(HWND, u32)> {
        unsafe extern "system" fn anotar(h: HWND, lista: LPARAM) -> BOOL {
            let lista = unsafe { &mut *(lista.0 as *mut Vec<(HWND, u32)>) };
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
            lista.push((h, pid));
            true.into()
        }
        let mut lista: Vec<(HWND, u32)> = Vec::new();
        let _ = unsafe { EnumWindows(Some(anotar), LPARAM(&raw mut lista as isize)) };
        lista
    }

    /// Lo mismo que pulsar la X en cada ventana.
    pub fn pedir_cierre(pids: &HashSet<u32>) {
        for (h, pid) in todas() {
            if pids.contains(&pid) {
                let _ = unsafe { PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            }
        }
    }

    /// Una ventana que el usuario puede ver, o que tiene minimizada.
    fn a_la_vista(h: HWND) -> bool {
        unsafe {
            if !IsWindowVisible(h).as_bool() {
                return false;
            }
            // Las apps suspendidas dejan ventanas "visibles" que Windows oculta.
            let mut oculta = 0u32;
            let _ = DwmGetWindowAttribute(
                h,
                DWMWA_CLOAKED,
                &raw mut oculta as *mut c_void,
                size_of::<u32>() as u32,
            );
            let mut r = RECT::default();
            let _ = GetWindowRect(h, &mut r);
            oculta == 0 && r.right - r.left > 1 && r.bottom - r.top > 1
        }
    }

    pub fn pids_con_ventana() -> HashSet<u32> {
        todas()
            .into_iter()
            .filter(|(h, _)| a_la_vista(*h))
            .map(|(_, pid)| pid)
            .collect()
    }

    pub fn terminar(pid: u32) {
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, pid) {
                let _ = TerminateProcess(h, 1);
                let _ = CloseHandle(h);
            }
        }
    }

    /// Identificador si es una app de la Microsoft Store.
    pub fn id_store(pid: u32) -> Option<String> {
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = [0u16; 512];
            let mut largo = buf.len() as u32;
            let r = GetApplicationUserModelId(h, &mut largo, Some(PWSTR(buf.as_mut_ptr())));
            let _ = CloseHandle(h);
            // `largo` incluye el cero final.
            (r.0 == 0 && largo > 1).then(|| String::from_utf16_lossy(&buf[..largo as usize - 1]))
        }
    }
}

/// Fuera de Windows la app solo se usa para desarrollar la interfaz.
#[cfg(not(windows))]
mod ventanas {
    use std::collections::HashSet;

    pub fn pedir_cierre(_: &HashSet<u32>) {}
    pub fn pids_con_ventana() -> HashSet<u32> {
        HashSet::new()
    }
    pub fn terminar(_: u32) {}
    pub fn id_store(_: u32) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    const WIN: &str = "C:\\Windows";

    #[test]
    fn no_toca_windows_ni_juegos_ni_la_propia_app() {
        assert!(intocable("explorer", "C:\\Windows\\explorer.exe", WIN));
        assert!(intocable("raro", "c:\\windows\\System32\\raro.exe", WIN));
        assert!(intocable(
            "optimizador-v4",
            "C:\\a\\optimizador-v4.exe",
            WIN
        ));
        assert!(intocable("sinruta", "", WIN));
        assert!(intocable(
            "eldenring",
            "D:\\SteamLibrary\\steamapps\\common\\ELDEN RING\\Game\\eldenring.exe",
            WIN
        ));
        // "C:\WindowsX" no es la carpeta de Windows.
        assert!(!intocable("app", "C:\\WindowsX\\app.exe", WIN));
        assert!(!intocable("discord", "C:\\Users\\a\\Discord.exe", WIN));
        assert!(!intocable(
            "wallpaper64",
            "C:\\Steam\\steamapps\\common\\wallpaper_engine\\wallpaper64.exe",
            WIN
        ));
    }

    #[test]
    fn solo_marca_lo_prescindible() {
        assert!(clasificar("onedrive", 0).unwrap().1);
        assert!(!clasificar("discord", 0).unwrap().1);
        // Cerrar G HUB quitaría los ajustes del ratón en plena partida.
        assert!(!clasificar("lghub", 0).unwrap().1);
        assert!(!clasificar("photoshop", 900 << 20).unwrap().1);
        assert!(clasificar("chico", 20 << 20).is_none());
    }

    #[test]
    fn lee_el_guid_en_cualquier_idioma() {
        let s =
            "GUID del plan de energ\u{fffd}a: 381B4222-F694-41F0-9685-FF5BB260DF2E  (Equilibrado)";
        assert_eq!(
            buscar_guid(s).as_deref(),
            Some("381b4222-f694-41f0-9685-ff5bb260df2e")
        );
        assert_eq!(buscar_guid("Error"), None);
    }

    #[test]
    fn reabre_el_proceso_principal_sin_argumentos_raros() {
        let p = |pid, padre, inicio, args: &[&str]| Proceso {
            pid,
            padre,
            inicio,
            exe: PathBuf::from("x"),
            args: args.iter().map(|a| a.to_string()).collect(),
            memoria: 1,
        };
        let g = Grupo {
            nombre: "Edge".into(),
            procesos: vec![
                p(5, Some(9), 100, &["--type=renderer"]),
                p(
                    9,
                    Some(1),
                    100,
                    &["--no-startup-window", "https://x.y/?t=1"],
                ),
            ],
        };
        let principal = g.principal().unwrap();
        assert_eq!(principal.pid, 9);
        assert_eq!(args_segundo_plano(&principal.args), ["--no-startup-window"]);
    }

    #[test]
    fn el_estado_sobrevive_al_cierre_de_la_app() {
        let archivo = std::env::temp_dir()
            .join(format!("optimizador-prueba-{}", std::process::id()))
            .join("modo.json");
        assert!(cargar(&archivo).is_none());
        let r = Restaurar {
            plan_energia_anterior: Some("abc".into()),
            cerrados: vec![Programa {
                clave: "x".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        guardar(&r, &archivo).unwrap();
        guardar(&r, &archivo).unwrap(); // sobrescribir también funciona
        let leido = cargar(&archivo).unwrap();
        assert_eq!(leido.plan_energia_anterior, r.plan_energia_anterior);
        assert_eq!(leido.cerrados, r.cerrados);
        fs::remove_dir_all(archivo.parent().unwrap()).unwrap();
    }
}
