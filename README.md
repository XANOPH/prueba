# Optimizador

App simple para Windows hecha en Rust (egui): muestra el estado del PC, prepara el
equipo para jugar, limpia y revisa los drivers. Es un solo `.exe`, sin instalación.

## Qué hace

- **Monitoreo:** CPU, RAM, GPU (uso y VRAM de todo el sistema, como el Administrador
  de tareas), todos los discos y los programas que más consumen.
- **Modo juego:** analiza lo abierto y propone un plan: cerrar programas en segundo
  plano, plan de energía Alto rendimiento y Modo de juego de Windows si está apagado.
  Nada se aplica sin confirmar. Nunca toca procesos de Windows, drivers, antivirus,
  lanzadores ni juegos abiertos. Si un programa sigue con una ventana abierta (por
  ejemplo, preguntando si guardar), lo deja abierto. Se puede cerrar la app y
  restaurar después: el estado se guarda en `%LOCALAPPDATA%\Optimizador`.
- **Limpieza:** libera RAM sin cerrar nada y borra temporales de más de un día,
  informes de errores y, si se pide, miniaturas, caché de sombreadores, descargas de
  Windows Update y la papelera. Las carpetas de Windows piden abrir como administrador.
- **Drivers:** revisa gráfica, chipset AMD, red, audio y dispositivos con error. Avisa
  si la gráfica tiene más de 6 meses o los demás más de 2 años, y enlaza a la descarga.
  Solo conoce la fecha del driver instalado, no si existe uno más nuevo.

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

## Pruebas

```
cargo test
```
