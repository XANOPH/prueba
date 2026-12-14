# Optimizador

App simple para Windows hecha en Rust (egui) para ver el estado del PC y, en
próximos pasos, activar un **modo juego** con un plan automático de qué cerrar.

## Estado

- [x] **Paso 1 – Monitoreo:** CPU (total y por núcleo), RAM, GPU (uso y VRAM,
      probado para AMD) y disco en tiempo real, más los programas que más consumen.
- [ ] Paso 2 – Modo juego con plan automático y botón de restaurar.
- [ ] Paso 3 – Limpieza de memoria y espacio.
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
