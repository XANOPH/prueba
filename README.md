# Optimizador

App simple para Windows hecha en Rust (egui) para ver el estado del PC y, en
próximos pasos, activar un **modo juego** con un plan automático de qué cerrar.

## Estado

- [x] **Paso 1 – Monitoreo:** CPU, RAM, GPU (uso y VRAM, pensado para AMD) y
      todos los discos en tiempo real, más los programas que más consumen.
- [x] **Paso 2 – Modo juego:** analiza lo abierto y propone un plan (cerrar
      programas en segundo plano, plan de energía Alto rendimiento, Modo de juego
      de Windows). Nada se aplica sin confirmar y todo se puede restaurar.
      Nunca toca procesos de Windows, drivers de AMD, antivirus ni lanzadores de juegos.
- [x] **Paso 3 – Limpieza:** liberar RAM de los programas abiertos (sin cerrarlos) y
      borrar temporales, informes de errores, papelera y, si se pide, miniaturas y
      caché de sombreadores. Muestra cuánto se liberará antes de borrar y deja los
      archivos recientes o en uso. Las carpetas de Windows piden abrir como administrador.
- [ ] Paso 4 – Revisión básica de drivers.

## Compilar

En Windows:

```
cargo build --release
```

Desde Linux (genera el `.exe`):

```
rustup target add x86_64-pc-windows-gnu
sudo apt install gcc-mingw-w64-x86-64
cargo build --release --target x86_64-pc-windows-gnu
```

El ejecutable queda en `target/.../release/optimizador.exe` y no necesita instalación.
