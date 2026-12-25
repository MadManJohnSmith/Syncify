# Tiempos de compilación

Medidas y opciones para compilar menos. Las cifras son de runners de GitHub
`ubuntu-22.04` (4 vCPU) y llevan la corrida de la que salen. Los runners varían
mucho entre sí (el mismo `cargo check` ha tardado entre 147 y 212 s): compara
solo cifras tomadas en la misma máquina.

## sccache entre worktrees (opcional)

Cada worktree tiene su propio target, así que un carril nuevo recompila todo.
`sccache` guarda lo que sale de `rustc` y lo reutiliza entre targets. Nada del
repo lo activa: quien no lo tenga compila igual que siempre.

Instálalo (`cargo install sccache --locked`, o el paquete de tu distro si es la
0.22 o posterior) y añade esto a tu shell, ejecutado dentro de cada checkout:

```bash
export RUSTC_WRAPPER=sccache
export SCCACHE_CACHE_SIZE=20G
export SCCACHE_BASEDIRS="$(git rev-parse --show-toplevel)"
export SCCACHE_BASEDIRS_VERBATIM_ENV_DEPS=CARGO_MANIFEST_DIR,CARGO_MANIFEST_PATH
```

- `SCCACHE_BASEDIRS` es la raíz **de ese checkout**. Sin ella los crates del
  repo no se reutilizan, porque sus rutas cambian en cada worktree.
- `SCCACHE_BASEDIRS_VERBATIM_ENV_DEPS` evita que un crate con
  `env!("CARGO_MANIFEST_DIR")` llegue con la ruta de otro checkout, el mismo
  problema que tiene compartir target (`docs/agents/wiki/entorno.md`).
- `sccache --show-stats` dice si acierta. Para dejar de usarlo,
  `unset RUSTC_WRAPPER`.

Medido el 2026-12-25 con esa configuración: `cargo check --workspace
--all-targets` más `cargo test --workspace --no-run`, primero en un worktree con
la caché vacía y después en otro, en la misma máquina:

| Corrida | Primer worktree | Segundo worktree |
|---|---|---|
| 51652494703 | 436 s | 236 s |
| 51691083853 | 457 s | 252 s |
| 51691146145 | 566 s | 290 s |

En el segundo se reutilizó el 100 % de lo que se puede guardar; sin
`SCCACHE_BASEDIRS`, el 72 %. La caché ocupa unos 600 MB.

Los binarios de prueba no se guardan nunca: enlazarlos cuesta lo mismo con
sccache que sin él.

## Perfil de release: LTO thin

Medido el 2026-12-24 en la corrida 51650135597, los dos modos en la misma
máquina:

| | `lto = true` | `lto = "thin"` |
|---|---|---|
| Compilar desde cero | 671 s | 455 s |
| Recompilar solo la app | 559 s | 333 s |
| Memoria máxima | 8,4 GB | 6,6 GB |
| Binario sin símbolos | 70,7 MB | 82,5 MB |
| Binario sin símbolos, comprimido (xz) | 19,3 MB | 20,1 MB |

El coste del motor de audio (`dsp_bench`, tres rondas por modo) difiere entre
0 % y 2,5 %, dentro del ruido. No se midió el arranque de la app. Se eligió
thin: el binario crece 12 MB en disco y menos de 1 MB en la descarga.

## Dónde se va el tiempo de una release

Compilación de Linux 51450993498 (56 min, antes de estos cambios): dependencias
4 min, app con LTO 14 min, paquete RPM 22 min, reempaquetar DEB y tarball 8 min.
El RPM lo pide `"targets": "all"` de `src-tauri/tauri.conf.json` y el workflow no
lo publica.

La caché de los dos workflows de release guardaba `src-tauri/target`, que no
existe; desde el #957 guarda `./target`, así que ahorra como mucho los ~4 min de
dependencias.

## Pruebas en suites

`src-tauri/tests/` enlazaba 381 binarios; ahora son 13
(`src-tauri/tests/README.md`). El target de la suite compilada pasa de 12 GB a
4,2 GB. Paso «Compilar binarios de test» del CI sobre el mismo commit base:

| | Antes (#957) | Después (#963) |
|---|---|---|
| Ubuntu | 279 s | 179 s |
| Windows | 741 s | 230 s |

Son runners distintos. En Ubuntu, `cargo check` tardó casi lo mismo en los dos
(100 y 106 s). En Windows tardó 220 y 144 s, así que parte de esa mejora es de
la máquina.
