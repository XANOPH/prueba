//! Revisión básica de drivers: GPU, chipset, red y audio, más cualquier
//! dispositivo que Windows marque con error.
//!
//! Se usa PowerShell (WMI) para leerlos; no se instala ni cambia nada.

use std::process::Command;

use serde_json::Value;

/// Días a partir de los cuales un driver se considera antiguo.
const DIAS_GPU: i64 = 180;
const DIAS_OTROS: i64 = 365;

pub const URL_AMD: &str = "https://www.amd.com/en/support/download/drivers.html";

#[derive(Clone, Debug, PartialEq)]
pub enum Estado {
    AlDia,
    Antiguo,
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

const SCRIPT: &str = r#"
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$ErrorActionPreference = 'SilentlyContinue'
$d = @(Get-CimInstance Win32_PnPSignedDriver | Where-Object {
    $_.DeviceName -and (
      $_.DeviceClass -eq 'DISPLAY' -or
      ($_.DeviceClass -eq 'NET' -and $_.Manufacturer -notlike 'Microsoft*' -and $_.DeviceName -notlike '*Virtual*') -or
      ($_.DeviceClass -eq 'MEDIA' -and $_.Manufacturer -notlike 'Microsoft*') -or
      ($_.DeviceClass -eq 'SYSTEM' -and ($_.Manufacturer -like 'AMD*' -or $_.Manufacturer -like 'Advanced Micro*') -and ($_.DeviceName -like '*Chipset*' -or $_.DeviceName -like '*PSP*' -or $_.DeviceName -like '*SMBus*' -or $_.DeviceName -like '*GPIO*' -or $_.DeviceName -like '*I2C*'))
    )
  } | Select-Object DeviceName, DeviceClass, DriverVersion, Manufacturer,
      @{n='Fecha';e={ if ($_.DriverDate) { $_.DriverDate.ToString('yyyy-MM-dd') } else { '' } }},
      @{n='Dias';e={ if ($_.DriverDate) { [int]((Get-Date) - $_.DriverDate).TotalDays } else { -1 } }})
$p = @(Get-CimInstance Win32_PnPEntity -Filter 'ConfigManagerErrorCode <> 0' |
  Select-Object Name, PNPClass, Manufacturer, ConfigManagerErrorCode)
$b = Get-CimInstance Win32_BaseBoard | Select-Object -First 1
$placa = ''
if ($b) { $placa = ($b.Manufacturer + ' ' + $b.Product).Trim() }
@{ drivers = $d; problemas = $p; placa = $placa } | ConvertTo-Json -Depth 3 -Compress
"#;

/// Lee los drivers. Tarda unos segundos (se llama desde un hilo).
pub fn revisar() -> Informe {
    let mut c = Command::new("powershell");
    c.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        SCRIPT,
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // sin ventana
    }
    let salida = match c.output() {
        Ok(o) => String::from_utf8_lossy(&o.stdout)
            .trim_start_matches('\u{feff}')
            .to_string(),
        Err(_) => {
            return Informe {
                error: Some("No se pudo ejecutar PowerShell para leer los drivers.".into()),
                ..Default::default()
            }
        }
    };
    match serde_json::from_str::<Value>(salida.trim()) {
        Ok(v) => interpretar(&v),
        Err(_) => Informe {
            error: Some("Windows no devolvió la lista de drivers.".into()),
            ..Default::default()
        },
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
    match clase {
        "DISPLAY" => "Tarjeta gráfica",
        "NET" if nombre.to_lowercase().contains("wi") => "Red Wi-Fi",
        "NET" => "Red",
        "MEDIA" => "Audio",
        "SYSTEM" => "Chipset",
        "Display" => "Tarjeta gráfica",
        "Net" => "Red",
        "Media" | "AudioEndpoint" => "Audio",
        "USB" => "USB",
        "Bluetooth" => "Bluetooth",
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
        22 => "Deshabilitado".into(),
        24 | 45 => "Desconectado o no presente".into(),
        43 => "Windows lo detuvo porque informó problemas".into(),
        c => format!("Windows informa un problema (código {c})"),
    }
}

fn interpretar(v: &Value) -> Informe {
    let placa = texto(v, "placa");
    let enlace_placa = (!placa.is_empty()).then(|| {
        format!(
            "https://www.google.com/search?q={}",
            format!("{placa} drivers soporte").replace(' ', "+")
        )
    });

    let mut drivers: Vec<Driver> = Vec::new();

    for d in v.get("drivers").map(lista).unwrap_or_default() {
        let nombre = texto(d, "DeviceName");
        let clase = texto(d, "DeviceClass");
        let fabricante = texto(d, "Manufacturer");
        let dias = d.get("Dias").and_then(|x| x.as_i64()).unwrap_or(-1);
        let limite = if clase == "DISPLAY" {
            DIAS_GPU
        } else {
            DIAS_OTROS
        };
        let estado = if dias > limite {
            Estado::Antiguo
        } else {
            Estado::AlDia
        };
        let enlace = if es_amd(&fabricante, &nombre) {
            Some(URL_AMD.to_string())
        } else {
            enlace_placa.clone()
        };
        // El chipset AMD aparece como muchos dispositivos: dejamos uno.
        if clase == "SYSTEM" && drivers.iter().any(|x| x.categoria == "Chipset") {
            continue;
        }
        if drivers.iter().any(|x| x.nombre == nombre) {
            continue;
        }
        drivers.push(Driver {
            nombre: if clase == "SYSTEM" {
                "Chipset AMD".into()
            } else {
                nombre.clone()
            },
            categoria: categoria(&clase, &nombre).into(),
            version: texto(d, "DriverVersion"),
            fecha: texto(d, "Fecha"),
            estado,
            enlace,
        });
    }

    for p in v.get("problemas").map(lista).unwrap_or_default() {
        let nombre = texto(p, "Name");
        let nombre = if nombre.is_empty() {
            "Dispositivo desconocido".to_string()
        } else {
            nombre
        };
        let codigo = p
            .get("ConfigManagerErrorCode")
            .and_then(|x| x.as_i64())
            .unwrap_or(0);
        // Los desconectados (p. ej. un USB que ya no está) no son un problema real.
        if codigo == 24 || codigo == 45 {
            continue;
        }
        let fabricante = texto(p, "Manufacturer");
        let estado = Estado::Error(explicar_error(codigo));
        if let Some(x) = drivers.iter_mut().find(|x| x.nombre == nombre) {
            x.estado = estado;
            continue;
        }
        let enlace = if es_amd(&fabricante, &nombre) {
            Some(URL_AMD.to_string())
        } else {
            enlace_placa.clone()
        };
        drivers.push(Driver {
            categoria: categoria(&texto(p, "PNPClass"), &nombre).into(),
            nombre,
            version: String::new(),
            fecha: String::new(),
            estado,
            enlace,
        });
    }

    // Primero los errores, luego los antiguos.
    drivers.sort_by_key(|d| match d.estado {
        Estado::Error(_) => 0,
        Estado::Antiguo => 1,
        Estado::AlDia => 2,
    });

    Informe {
        drivers,
        placa,
        error: None,
    }
}

/// Abre un enlace en el navegador predeterminado.
pub fn abrir_url(url: &str) {
    #[cfg(windows)]
    unsafe {
        use windows::core::{w, HSTRING, PCWSTR};
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let url = HSTRING::from(url);
        ShellExecuteW(
            None,
            w!("open"),
            &url,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("xdg-open").arg(url).spawn();
    }
}

/// Abre Windows Update en Configuración.
pub fn abrir_windows_update() {
    let _ = Command::new("explorer")
        .arg("ms-settings:windowsupdate")
        .spawn();
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn interpreta_salida_de_powershell() {
        let json = r#"{"drivers":[
            {"DeviceName":"AMD Radeon RX 6650 XT","DeviceClass":"DISPLAY","DriverVersion":"32.0.12011.1036","Manufacturer":"Advanced Micro Devices, Inc.","Fecha":"2024-06-01","Dias":400},
            {"DeviceName":"Realtek PCIe 2.5GbE Family Controller","DeviceClass":"NET","DriverVersion":"10.68","Manufacturer":"Realtek","Fecha":"2026-10-01","Dias":70},
            {"DeviceName":"AMD SMBus","DeviceClass":"SYSTEM","DriverVersion":"5.12","Manufacturer":"Advanced Micro Devices, Inc","Fecha":"2025-01-01","Dias":700},
            {"DeviceName":"AMD GPIO Controller","DeviceClass":"SYSTEM","DriverVersion":"2.2","Manufacturer":"Advanced Micro Devices, Inc","Fecha":"2025-01-01","Dias":700}
          ],
          "problemas":{"Name":"Realtek High Definition Audio","PNPClass":"MEDIA","Manufacturer":"Realtek","ConfigManagerErrorCode":28},
          "placa":"ASUSTeK COMPUTER INC. TUF GAMING B550-PLUS"}"#;
        let i = interpretar(&serde_json::from_str(json).unwrap());
        assert_eq!(i.drivers.len(), 4); // GPU, red, un solo chipset, audio con error
        assert!(matches!(i.drivers[0].estado, Estado::Error(_)));
        let gpu = i
            .drivers
            .iter()
            .find(|d| d.categoria == "Tarjeta gráfica")
            .unwrap();
        assert_eq!(gpu.estado, Estado::Antiguo);
        assert_eq!(gpu.enlace.as_deref(), Some(URL_AMD));
        let red = i.drivers.iter().find(|d| d.categoria == "Red").unwrap();
        assert_eq!(red.estado, Estado::AlDia);
        assert!(red.enlace.as_ref().unwrap().contains("B550"));
    }
}
