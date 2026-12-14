//! Modo juego: analiza qué está corriendo, propone un plan y lo aplica.
//!
//! Reglas de seguridad:
//! - Nunca se tocan procesos de Windows, drivers ni antivirus.
//! - Solo se consideran procesos del usuario actual (no de SYSTEM).
//! - Primero se pide a cada programa que se cierre; solo si no responde se fuerza.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::thread;
use std::time::Duration;

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System, UpdateKind};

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
    // Esta misma app
    "optimizador",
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
    ("medal", "Medal (grabación)"),
    ("lghub", "Logitech G HUB"),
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
    ("code", "Visual Studio Code"),
];

/// Uso mínimo para proponer un programa desconocido.
const MIN_MB_DESCONOCIDO: u64 = 150;

#[derive(Clone, Debug)]
pub enum Tipo {
    Cerrar {
        clave: String,
        exe: Option<PathBuf>,
        pids: Vec<u32>,
    },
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

/// Lo necesario para deshacer el modo juego.
#[derive(Clone, Debug, Default)]
pub struct Restaurar {
    pub plan_energia_anterior: Option<String>,
    pub modo_juego_anterior: Option<u32>,
    pub reabrir: Vec<PathBuf>,
    pub cerrados: Vec<String>,
    pub memoria_liberada: u64,
    pub errores: Vec<String>,
}

fn clave(nombre: &str) -> String {
    let n = nombre.to_ascii_lowercase();
    n.strip_suffix(".exe").unwrap_or(&n).to_string()
}

fn bonito(nombre: &str) -> String {
    let n = nombre.strip_suffix(".exe").unwrap_or(nombre);
    n.strip_suffix(".EXE").unwrap_or(n).to_string()
}

/// Revisa el sistema y arma el plan. Tarda ~1 s (se llama desde un hilo).
pub fn analizar() -> Plan {
    let mut acciones = Vec::new();

    if let Ok(mut sys) = System::new_with_specifics(RefreshKind::nothing()) {
        let kind = ProcessRefreshKind::nothing()
            .with_memory()
            .with_cpu()
            .with_exe(UpdateKind::OnlyIfNotSet)
            .with_user(UpdateKind::OnlyIfNotSet);
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
        thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);

        let yo = sysinfo::get_current_pid().ok();
        let mi_usuario = yo
            .and_then(|p| sys.process(p))
            .and_then(|p| p.user_id().cloned());

        // Agrupar por nombre de programa.
        struct Grupo {
            nombre: String,
            exe: Option<PathBuf>,
            pids: Vec<u32>,
            memoria: u64,
        }
        let mut grupos: HashMap<String, Grupo> = HashMap::new();
        for (pid, p) in sys.processes() {
            if Some(*pid) == yo || p.thread_kind().is_some() {
                continue;
            }
            // Solo procesos del usuario actual.
            if mi_usuario.is_some() && p.user_id() != mi_usuario.as_ref() {
                continue;
            }
            let nombre = p.name().to_string_lossy().to_string();
            let k = clave(&nombre);
            if k.is_empty() || PROTEGIDOS.contains(&k.as_str()) {
                continue;
            }
            // Nada que viva dentro de C:\Windows.
            if let Some(exe) = p.exe() {
                let ruta = exe.to_string_lossy().to_ascii_lowercase();
                if ruta.starts_with("c:\\windows") {
                    continue;
                }
            }
            let g = grupos.entry(k).or_insert_with(|| Grupo {
                nombre: bonito(&nombre),
                exe: p.exe().map(|e| e.to_path_buf()),
                pids: Vec::new(),
                memoria: 0,
            });
            g.pids.push(pid.as_u32());
            g.memoria += p.memory();
        }

        let mut programas: Vec<Accion> = grupos
            .into_iter()
            .filter_map(|(k, g)| {
                let mb = g.memoria / (1024 * 1024);
                let (titulo, detalle, marcada) =
                    if let Some((_, d)) = RECOMENDADOS.iter().find(|(n, _)| *n == k) {
                        (format!("Cerrar {}", g.nombre), d.to_string(), true)
                    } else if let Some((_, d)) = OPCIONALES.iter().find(|(n, _)| *n == k) {
                        (
                            format!("Cerrar {}", g.nombre),
                            format!("{d} · opcional, quizá lo uses al jugar"),
                            false,
                        )
                    } else if mb >= MIN_MB_DESCONOCIDO {
                        (
                            format!("Cerrar {}", g.nombre),
                            "Programa abierto que usa bastante memoria".to_string(),
                            false,
                        )
                    } else {
                        return None;
                    };
                Some(Accion {
                    tipo: Tipo::Cerrar {
                        clave: k,
                        exe: g.exe,
                        pids: g.pids,
                    },
                    titulo,
                    detalle,
                    memoria: g.memoria,
                    marcada,
                })
            })
            .collect();
        programas.sort_by(|a, b| b.marcada.cmp(&a.marcada).then(b.memoria.cmp(&a.memoria)));
        acciones.extend(programas);
    }

    if plan_energia_actual()
        .map(|g| g != ALTO_RENDIMIENTO)
        .unwrap_or(cfg!(not(windows)))
    {
        acciones.push(Accion {
            tipo: Tipo::PlanEnergia,
            titulo: "Plan de energía: Alto rendimiento".into(),
            detalle: "La CPU no baja su frecuencia mientras juegas".into(),
            memoria: 0,
            marcada: true,
        });
    }
    if modo_juego_windows() != Some(1) {
        acciones.push(Accion {
            tipo: Tipo::ModoJuegoWindows,
            titulo: "Activar el Modo de juego de Windows".into(),
            detalle: "Windows da prioridad al juego y evita reinicios por actualizaciones".into(),
            memoria: 0,
            marcada: true,
        });
    }

    Plan { acciones }
}

/// Aplica las acciones marcadas y devuelve cómo deshacerlas.
pub fn aplicar(plan: &Plan) -> Restaurar {
    let mut r = Restaurar::default();
    for a in plan.acciones.iter().filter(|a| a.marcada) {
        match &a.tipo {
            Tipo::Cerrar { clave, exe, pids } => {
                if cerrar(clave, pids) {
                    r.cerrados
                        .push(a.titulo.trim_start_matches("Cerrar ").to_string());
                    r.memoria_liberada += a.memoria;
                    if let Some(e) = exe {
                        r.reabrir.push(e.clone());
                    }
                } else {
                    r.errores.push(format!("No se pudo cerrar {}", clave));
                }
            }
            Tipo::PlanEnergia => {
                r.plan_energia_anterior = plan_energia_actual();
                if !cambiar_plan_energia(ALTO_RENDIMIENTO) {
                    r.errores
                        .push("No se pudo cambiar el plan de energía".into());
                }
            }
            Tipo::ModoJuegoWindows => {
                r.modo_juego_anterior = Some(modo_juego_windows().unwrap_or(0));
                if !fijar_modo_juego_windows(1) {
                    r.errores
                        .push("No se pudo activar el Modo de juego de Windows".into());
                }
            }
        }
    }
    r
}

/// Deshace lo aplicado. Con `reabrir` vuelve a abrir los programas cerrados.
pub fn restaurar(r: &Restaurar, reabrir: bool) {
    if let Some(g) = &r.plan_energia_anterior {
        cambiar_plan_energia(g);
    }
    if let Some(v) = r.modo_juego_anterior {
        fijar_modo_juego_windows(v);
    }
    if reabrir {
        for exe in &r.reabrir {
            let _ = Command::new(exe).spawn();
        }
    }
}

// ---------- Cerrar programas ----------

fn cerrar(clave: &str, pids: &[u32]) -> bool {
    // 1) Pedir amablemente que se cierre (como pulsar la X).
    let _ = comando("taskkill", &["/IM", &format!("{clave}.exe")]);
    thread::sleep(Duration::from_millis(2500));

    // 2) Forzar los que sigan abiertos.
    let mut sys = match System::new_with_specifics(RefreshKind::nothing()) {
        Ok(s) => s,
        Err(_) => return false,
    };
    let lista: Vec<Pid> = pids.iter().map(|p| Pid::from_u32(*p)).collect();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&lista),
        true,
        ProcessRefreshKind::nothing(),
    );
    for pid in &lista {
        if let Some(p) = sys.process(*pid) {
            p.kill();
        }
    }
    thread::sleep(Duration::from_millis(300));
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&lista),
        true,
        ProcessRefreshKind::nothing(),
    );
    lista.iter().all(|pid| sys.process(*pid).is_none())
}

// ---------- Plan de energía ----------

/// GUID del plan "Alto rendimiento" de Windows.
const ALTO_RENDIMIENTO: &str = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";

fn plan_energia_actual() -> Option<String> {
    let salida = comando("powercfg", &["/getactivescheme"])?;
    // "GUID del plan de energía: 381b4222-...  (Equilibrado)"
    salida
        .split_whitespace()
        .find(|t| t.len() == 36 && t.matches('-').count() == 4)
        .map(|s| s.to_ascii_lowercase())
}

fn cambiar_plan_energia(guid: &str) -> bool {
    if comando_ok("powercfg", &["/setactive", guid]) {
        return true;
    }
    // En algunos equipos el plan está oculto: se duplica y se activa.
    if guid == ALTO_RENDIMIENTO {
        let _ = comando("powercfg", &["/duplicatescheme", guid, guid]);
        return comando_ok("powercfg", &["/setactive", guid]);
    }
    false
}

// ---------- Modo de juego de Windows ----------

const CLAVE_GAMEBAR: &str = "HKCU\\Software\\Microsoft\\GameBar";

fn modo_juego_windows() -> Option<u32> {
    let s = comando(
        "reg",
        &["query", CLAVE_GAMEBAR, "/v", "AutoGameModeEnabled"],
    )?;
    let hex = s.split_whitespace().find(|t| t.starts_with("0x"))?;
    u32::from_str_radix(hex.trim_start_matches("0x"), 16).ok()
}

fn fijar_modo_juego_windows(v: u32) -> bool {
    comando_ok(
        "reg",
        &[
            "add",
            CLAVE_GAMEBAR,
            "/v",
            "AutoGameModeEnabled",
            "/t",
            "REG_DWORD",
            "/d",
            &v.to_string(),
            "/f",
        ],
    )
}

// ---------- Utilidades ----------

fn crear(programa: &str, args: &[&str]) -> Command {
    let mut c = Command::new(programa);
    c.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

fn comando(programa: &str, args: &[&str]) -> Option<String> {
    let o = crear(programa, args).output().ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).to_string())
}

fn comando_ok(programa: &str, args: &[&str]) -> bool {
    crear(programa, args)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}
