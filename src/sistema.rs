//! Utilidades de Windows que comparten los demás módulos.

use std::path::PathBuf;
use std::process::Command;

/// Carpeta de Windows (normalmente `C:\Windows`).
pub fn carpeta_windows() -> PathBuf {
    std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Windows"))
}

/// Prepara una herramienta de Windows, sin ventana de consola. Se usa su ruta
/// completa en System32: así nunca se ejecuta otro programa con el mismo nombre
/// que esté junto a la app (importante cuando se abre como administrador).
pub fn herramienta(relativa: &str, args: &[&str]) -> Command {
    let mut c = Command::new(carpeta_windows().join("System32").join(relativa));
    c.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

/// Ejecuta una herramienta y devuelve su salida si terminó bien.
pub fn salida(relativa: &str, args: &[&str]) -> Option<String> {
    let o = herramienta(relativa, args).output().ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).to_string())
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

#[cfg(windows)]
fn shell_execute(verbo: &str, archivo: &std::ffi::OsStr) -> bool {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let r = unsafe {
        ShellExecuteW(
            None,
            &HSTRING::from(verbo),
            &HSTRING::from(archivo),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    r.0 as isize > 32
}

/// Abre un enlace (web o `ms-settings:`) con el programa predeterminado.
/// Devuelve falso si Windows no pudo abrirlo.
pub fn abrir(url: &str) -> bool {
    #[cfg(windows)]
    {
        shell_execute("open", url.as_ref())
    }
    #[cfg(not(windows))]
    {
        Command::new("xdg-open").arg(url).spawn().is_ok()
    }
}

/// Vuelve a abrir la app pidiendo permisos de administrador.
/// Devuelve true si se lanzó (entonces esta ventana debe cerrarse).
pub fn reabrir_como_admin() -> bool {
    #[cfg(windows)]
    {
        std::env::current_exe().is_ok_and(|exe| shell_execute("runas", exe.as_os_str()))
    }
    #[cfg(not(windows))]
    {
        false
    }
}
