//! Revisión básica de drivers: GPU, chipset, red y audio, más cualquier
//! dispositivo que Windows marque con error.
//!
//! Se usa PowerShell (WMI) para leerlos; no se instala ni cambia nada.

use serde_json::Value;

use crate::sistema::herramienta;

/// Días a partir de los cuales conviene mirar si hay un driver más nuevo. Fuera de
/// la gráfica los fabricantes publican poco: dos años es normal.
const DIAS_GPU: i64 = 180;
const DIAS_OTROS: i64 = 730;

pub const URL_AMD: &str = "https://www.amd.com/en/support/download/drivers.html";

#[derive(Clone, Debug, PartialEq)]
pub enum Estado {
    Bien(String),
    Aviso(String),
    Error(String),
}

#[derive(Clone, Debug)]
pub struct Driver {
    pub nombre: String,
    pub categoria: String,
    pub version: String,
    pub fecha: String,
    pub estado: Estado,
    /// Dónde descargar una versión nueva.
    pub enlace: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Informe {
    pub drivers: Vec<Driver>,
    pub placa: String,
    pub error: Option<String>,
}

// Los drivers que trae Windows se reconocen por su proveedor, no por el fabricante
// del aparato, y su fecha no dice nada: Microsoft les pone 2006 a propósito.
const SCRIPT: &str = r#"
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$ErrorActionPreference = 'SilentlyContinue'
$d = @(Get-CimInstance Win32_PnPSignedDriver | Where-Object {
    $_.DeviceName -and (
      $_.DeviceClass -eq 'DISPLAY' -or
      ($_.DeviceClass -eq 'NET' -and $_.DeviceID -match '^(PCI|USB)\\') -or
      ($_.DeviceClass -eq 'MEDIA' -and $_.DriverProviderName -notlike 'Microsoft*') -or
      ($_.DeviceClass -eq 'SYSTEM' -and $_.DriverProviderName -match '^(AMD|Advanced Micro)')
    )
  } | Select-Object DeviceName, DeviceClass, DriverVersion, Manufacturer, DriverProviderName,
      @{n='Fecha';e={ if ($_.DriverDate) { $_.DriverDate.ToString('yyyy-MM-dd') } else { '' } }},
      @{n='Dias';e={ if ($_.DriverDate) { [int]((Get-Date) - $_.DriverDate).TotalDays } else { -1 } }})
$p = @(Get-CimInstance Win32_PnPEntity -Filter 'ConfigManagerErrorCode <> 0' |
  Select-Object Name, PNPClass, Manufacturer, ConfigManagerErrorCode)
$b = Get-CimInstance Win32_BaseBoard | Select-Object -First 1
$placa = ''
if ($b) { $placa = ($b.Manufacturer + ' ' + $b.Product).Trim() }
$a = Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}\0*' |
  Where-Object { $_.RadeonSoftwareVersion } | Select-Object -First 1
@{ drivers = $d; problemas = $p; placa = $placa; adrenalin = [string]$a.RadeonSoftwareVersion } |
  ConvertTo-Json -Depth 3 -Compress
"#;

/// Lee los drivers. Tarda unos segundos (se llama desde un hilo).
pub fn revisar() -> Informe {
    let fallo = |e: &str| Informe {
        error: Some(e.into()),
        ..Default::default()
    };
    let salida = match herramienta(
        "WindowsPowerShell\\v1.0\\powershell.exe",
        &["-NoProfile", "-NonInteractive", "-Command", SCRIPT],
    )
    .output()
    {
        Ok(o) => String::from_utf8_lossy(&o.stdout).to_string(),
        Err(_) => return fallo("No se pudo ejecutar PowerShell para leer los drivers."),
    };
    match serde_json::from_str::<Value>(salida.trim_start_matches('\u{feff}').trim()) {
        Ok(v) => interpretar(&v),
        Err(_) => fallo("Windows no devolvió la lista de drivers."),
    }
}

fn lista(v: &Value) -> Vec<&Value> {
    match v {
        Value::Array(a) => a.iter().collect(),
        Value::Object(_) => vec![v],
        _ => vec![],
    }
}

fn texto(v: &Value, k: &str) -> String {
    v.get(k)
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string()
}

fn categoria(clase: &str, nombre: &str) -> &'static str {
    let n = nombre.to_lowercase();
    let wifi = ["wi-fi", "wifi", "wireless", "wlan", "802.11"];
    match clase.to_uppercase().as_str() {
        "DISPLAY" => "Tarjeta gráfica",
        "NET" if wifi.iter().any(|w| n.contains(w)) => "Red Wi-Fi",
        "NET" => "Red",
        "MEDIA" | "AUDIOENDPOINT" => "Audio",
        "SYSTEM" => "Chipset",
        "USB" => "USB",
        "BLUETOOTH" => "Bluetooth",
        _ => "Dispositivo",
    }
}

fn es_amd(fabricante: &str, nombre: &str) -> bool {
    let f = fabricante.to_lowercase();
    let n = nombre.to_lowercase();
    f.contains("amd")
        || f.contains("advanced micro")
        || n.contains("radeon")
        || n.starts_with("amd")
}

fn explicar_error(codigo: i64) -> String {
    match codigo {
        1 | 18 | 28 | 31 | 39 => "Falta el driver o está dañado".into(),
        10 => "El dispositivo no puede iniciarse".into(),
        43 => "Windows lo detuvo porque informó problemas".into(),
        c => format!("Windows informa un problema (código {c})"),
    }
}

/// Codifica un texto para usarlo en una dirección web.
fn para_url(t: &str) -> String {
    t.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' => (b as char).to_string(),
            b' ' => "+".into(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn hace(dias: i64) -> String {
    match dias {
        d if d >= 730 => format!("hace {} años", d / 365),
        d if d >= 60 => format!("hace {} meses", d / 30),
        d => format!("hace {d} días"),
    }
}

/// Estado según quién hizo el driver y de cuándo es. Solo se conoce la fecha, no
/// si hay uno más nuevo, así que no se afirma que esté "al día".
fn evaluar(es_gpu: bool, proveedor: &str, dias: i64) -> Estado {
    let generico = proveedor.to_lowercase().starts_with("microsoft");
    let limite = if es_gpu { DIAS_GPU } else { DIAS_OTROS };
    match (generico, es_gpu) {
        (true, true) => Estado::Error("Usa el driver básico de Windows: falta el oficial".into()),
        (true, false) => Estado::Bien("Driver incluido en Windows".into()),
        _ if dias < 0 => Estado::Bien("Funciona; sin fecha".into()),
        _ if dias > limite => Estado::Aviso(format!("De {}, mira si hay uno nuevo", hace(dias))),
        _ => Estado::Bien(format!("Reciente, de {}", hace(dias))),
    }
}

fn interpretar(v: &Value) -> Informe {
    let placa = texto(v, "placa");
    let adrenalin = texto(v, "adrenalin");
    let enlace = |fabricante: &str, nombre: &str| {
        if es_amd(fabricante, nombre) {
            Some(URL_AMD.to_string())
        } else {
            (!placa.is_empty()).then(|| {
                format!(
                    "https://www.google.com/search?q={}",
                    para_url(&format!("{placa} drivers soporte"))
                )
            })
        }
    };
    let dias = |d: &Value| d.get("Dias").and_then(Value::as_i64).unwrap_or(-1);

    let mut drivers: Vec<Driver> = Vec::new();
    let leidos = v.get("drivers").map(lista).unwrap_or_default();
    if leidos.is_empty() {
        return Informe {
            placa,
            error: Some("Windows no devolvió ningún driver. Prueba a revisar de nuevo.".into()),
            ..Default::default()
        };
    }

    let es_clase = |d: &Value, c: &str| texto(d, "DeviceClass").eq_ignore_ascii_case(c);

    // El chipset AMD son muchos dispositivos, algunos con fechas viejas aunque el
    // paquete esté al día: cuenta el más nuevo.
    let chipset = leidos
        .iter()
        .filter(|d| es_clase(d, "SYSTEM"))
        .min_by_key(|d| match dias(d) {
            n if n < 0 => i64::MAX,
            n => n,
        });

    for d in leidos
        .iter()
        .filter(|d| !es_clase(d, "SYSTEM"))
        .chain(chipset)
    {
        let nombre = texto(d, "DeviceName");
        if drivers.iter().any(|x| x.nombre == nombre) {
            continue;
        }
        let clase = texto(d, "DeviceClass");
        let es_gpu = es_clase(d, "DISPLAY");
        let version = if es_gpu && !adrenalin.is_empty() && nombre.contains("Radeon") {
            format!("Adrenalin {adrenalin}")
        } else {
            format!("v{}", texto(d, "DriverVersion"))
        };
        drivers.push(Driver {
            categoria: categoria(&clase, &nombre).into(),
            version: if version == "v" {
                String::new()
            } else {
                version
            },
            fecha: texto(d, "Fecha"),
            estado: evaluar(es_gpu, &texto(d, "DriverProviderName"), dias(d)),
            enlace: enlace(&texto(d, "Manufacturer"), &nombre),
            nombre: if es_clase(d, "SYSTEM") {
                "Chipset AMD".into()
            } else {
                nombre
            },
        });
    }

    for p in v.get("problemas").map(lista).unwrap_or_default() {
        let codigo = p
            .get("ConfigManagerErrorCode")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        // 24 y 45: ya no está conectado, no es un problema.
        if matches!(codigo, 0 | 24 | 45) {
            continue;
        }
        let nombre = match texto(p, "Name") {
            n if n.is_empty() => "Dispositivo desconocido".to_string(),
            n => n,
        };
        let estado = if codigo == 22 {
            // Alguien lo desactivó a propósito.
            Estado::Aviso("Está desactivado en Windows".into())
        } else {
            Estado::Error(explicar_error(codigo))
        };
        if let Some(x) = drivers.iter_mut().find(|x| x.nombre == nombre) {
            x.estado = estado;
            continue;
        }
        drivers.push(Driver {
            categoria: categoria(&texto(p, "PNPClass"), &nombre).into(),
            enlace: enlace(&texto(p, "Manufacturer"), &nombre).filter(|_| codigo != 22),
            nombre,
            version: String::new(),
            fecha: String::new(),
            estado,
        });
    }

    // Primero los errores, luego los avisos.
    drivers.sort_by_key(|d| match d.estado {
        Estado::Error(_) => 0,
        Estado::Aviso(_) => 1,
        Estado::Bien(_) => 2,
    });

    Informe {
        drivers,
        placa,
        error: None,
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn leer(json: &str) -> Informe {
        interpretar(&serde_json::from_str(json).unwrap())
    }

    #[test]
    fn interpreta_salida_de_powershell() {
        let i = leer(
            r#"{"drivers":[
            {"DeviceName":"AMD Radeon RX 6650 XT","DeviceClass":"DISPLAY","DriverVersion":"32.0.12011.1036","Manufacturer":"Advanced Micro Devices, Inc.","DriverProviderName":"Advanced Micro Devices, Inc.","Fecha":"2024-06-01","Dias":400},
            {"DeviceName":"Realtek PCIe 2.5GbE Family Controller","DeviceClass":"NET","DriverVersion":"10.68","Manufacturer":"Realtek","DriverProviderName":"Realtek","Fecha":"2026-10-01","Dias":70},
            {"DeviceName":"AMD GPIO Controller","DeviceClass":"SYSTEM","DriverVersion":"2.2","Manufacturer":"Advanced Micro Devices, Inc","DriverProviderName":"AMD","Fecha":"2021-01-01","Dias":2100},
            {"DeviceName":"AMD SMBus","DeviceClass":"SYSTEM","DriverVersion":"5.12","Manufacturer":"Advanced Micro Devices, Inc","DriverProviderName":"AMD","Fecha":"2026-08-01","Dias":140}
          ],
          "problemas":{"Name":"Realtek High Definition Audio","PNPClass":"MEDIA","Manufacturer":"Realtek","ConfigManagerErrorCode":28},
          "placa":"ASUSTeK COMPUTER INC. TUF GAMING B550-PLUS","adrenalin":"26.11.2"}"#,
        );
        assert_eq!(i.drivers.len(), 4); // GPU, red, un solo chipset, audio con error
        assert!(matches!(i.drivers[0].estado, Estado::Error(_)));
        let de = |c: &str| i.drivers.iter().find(|d| d.categoria == c).unwrap();
        let gpu = de("Tarjeta gráfica");
        assert!(matches!(gpu.estado, Estado::Aviso(_)));
        assert_eq!(gpu.enlace.as_deref(), Some(URL_AMD));
        assert_eq!(gpu.version, "Adrenalin 26.11.2");
        assert!(matches!(de("Red").estado, Estado::Bien(_)));
        assert!(de("Red").enlace.as_ref().unwrap().contains("B550"));
        // Cuenta el componente más nuevo del chipset, no el GPIO de 2021.
        assert_eq!(de("Chipset").version, "v5.12");
        assert!(matches!(de("Chipset").estado, Estado::Bien(_)));
    }

    #[test]
    fn el_driver_generico_no_es_antiguo_salvo_en_la_grafica() {
        // Microsoft fecha sus drivers en 2006.
        assert!(matches!(evaluar(false, "Microsoft", 7000), Estado::Bien(_)));
        assert!(matches!(evaluar(true, "Microsoft", 7000), Estado::Error(_)));
    }

    #[test]
    fn sin_drivers_es_un_error_y_no_todo_bien() {
        assert!(leer(r#"{"drivers":[],"problemas":[],"placa":""}"#)
            .error
            .is_some());
    }

    #[test]
    fn desactivado_avisa_y_desconectado_se_ignora() {
        let i = leer(
            r#"{"drivers":{"DeviceName":"x","DeviceClass":"NET","DriverProviderName":"y","Dias":1},
            "problemas":[{"Name":"Intel Wireless-AC 9260","PNPClass":"Net","ConfigManagerErrorCode":22},
                         {"Name":"USB viejo","PNPClass":"USB","ConfigManagerErrorCode":45}]}"#,
        );
        assert_eq!(i.drivers.len(), 2);
        assert_eq!(i.drivers[0].categoria, "Red Wi-Fi");
        assert!(matches!(i.drivers[0].estado, Estado::Aviso(_)));
    }

    #[test]
    fn el_enlace_admite_simbolos_en_la_placa() {
        assert_eq!(para_url("Micro-Star B550 & C#"), "Micro-Star+B550+%26+C%23");
    }
}
