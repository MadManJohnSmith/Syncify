# VM de compilación (`cloud-build`)

Las compilaciones y suites pesadas corren por defecto en una VM de GCP (spot,
`c2d-highcpu-32`: 32 vCPU, 62 GiB, Ubuntu 26.04 como `ubuntu-latest` del CI) en
vez de en TARDIS (4C/8T) o gallifrey. En la sesión del consolidado #547
(2026-11-30 → 12-01), 125 comandos de build/test sumaron 184.5 min de espera en
TARDIS, y las compilaciones en frío por carril tardaban 7–10 min.

Medido en la VM el 2026-12-12 sobre `origin/main`:

| Paso | Carril nuevo (target vacío) | Incremental |
|---|---|---|
| `npm --prefix ui run build` | 21 s | — |
| `cargo check --workspace --all-targets --locked` | 125–138 s | 11 s (tras tocar `main.rs`) |
| `cargo nextest run --workspace` (compilar + 2811 tests) | 201 s (la suite sola: 38–46 s) | — |

**Reglas**

- La VM es **solo para compilar y probar**. No se lanzan agentes ni se guardan
  credenciales ahí (ni tokens de proveedores, ni `gh`). El agente sigue en la
  máquina local y solo invoca `cloud-build run`.
- `cloud-build run` copia **todo archivo no versionado que `.gitignore` no
  excluya**. Un secreto dentro del checkout (por ejemplo un `.npmrc` con token
  en la raíz) viajaría a la VM: ignóralo en `.gitignore` o guárdalo fuera del
  checkout. `.env` ya está ignorado.
- No sustituye a las puertas: CI sigue siendo la autoridad, y
  `tools/prepush-check.sh` puede correr en local o en la VM indistintamente.
- La VM se apaga sola tras 10 min sin trabajo. Si es reclamada (spot), el
  comando falla con error de SSH: se reintenta y `cloud-build` la vuelve a
  encender.

## Cómo funciona

`cloud-build run -- <comando>` sincroniza el checkout actual a
`~/work/<host>-<carpeta>` en la VM y ejecuta el comando en el mismo
subdirectorio relativo. La lista de archivos la decide git (versionados + no
versionados sin ignorar, así que viajan los marcadores de `src-tauri/binaries/`
y `.env.example`). En la VM hay un repo git mínimo, sin historia, con un commit
por sincronización. `target/`, `ui/node_modules` y `.venv` remotos persisten
entre corridas, y `sccache` se comparte. Cada carril (`~/dev/lanes/<x>`,
worktrees) tiene su propio directorio remoto, así que la convención
`CARGO_TARGET_DIR=$HOME/.cache/syncify-target-<carpeta>` se mantiene.

Requisitos locales: `gcloud` con sesión iniciada y `~/.config/cloud-build/config.env`
(TARDIS y gallifrey ya lo tienen). `cloud-build vm status` muestra el estado.

## Preparación del checkout en la VM (una vez por carril)

```bash
cloud-build run -- 'sudo bash scripts/install_native_deps.sh \
  && rustup toolchain install \
  && curl -LsSf https://get.nexte.st/0.9.151/linux | tar zxf - -C ~/.cargo/bin \
  && python3 -m venv .venv && .venv/bin/pip install -q -r scripts/requirements.txt \
  && fnm use 20 && npm install && npm --prefix ui ci && npm --prefix ui run build'
```

- `install_native_deps.sh` es la fuente única de paquetes nativos (la misma que
  CI). nextest va fijado a la versión de `ci.yml`.
- `npm --prefix ui run build` es obligatorio antes de cualquier `cargo check`:
  `tauri::generate_context!()` exige que exista `frontendDist` (`ui/dist`).
  Repítelo cuando cambie la UI.

## Recetas

`SYNCIFY_ANIMATED_WEBP_E2E=0` reproduce lo que hace el preflight del CI: el
ffmpeg de Ubuntu no decodifica el WebP animado del fixture, y sin esa variable
fallan dos tests (`animated_cover_mp4_sidecar_test`,
`flac_picture_compatibility_test`).

Para ejecutarlos de verdad, usa el ffmpeg fijado, el mismo que lleva la app:
`python3 scripts/dependency_manager.py install ffmpeg` lo deja en `bin/` (sin
versionar); pon la carpeta de su ejecutable al principio de `PATH`.

```bash
# Las puertas de Rust de AGENTS.md, en la VM
cloud-build run -- 'export SYNCIFY_ANIMATED_WEBP_E2E=0 \
  && cargo check --workspace --all-targets --locked \
  && cargo clippy --workspace --all-targets --locked --features syncify-tauri/test-helpers -- -D warnings \
  && cargo fmt --all -- --check \
  && cargo nextest run --workspace --locked --no-fail-fast --features syncify-tauri/test-helpers \
  && cargo test --workspace --locked --doc \
  && cargo test --locked --features syncify-tauri/test-helpers --test batch_50_audit_test -- --test-threads=1'

# Tests offline (igual que CI; la VM ya permite user namespaces)
cloud-build run -- "SYNCIFY_ANIMATED_WEBP_E2E=0 unshare -rn sh -c 'ip link set lo up && exec cargo nextest run --workspace --locked --offline --features syncify-tauri/test-helpers'"

# UI y Python
cloud-build run -- 'fnm use 20 && npm --prefix ui run build && npm --prefix ui run test:run'
cloud-build run -- '.venv/bin/python -m unittest discover -s scripts/tests'

# Build de producción y traer el AppImage/DEB a ~/Downloads/cloud-build/<host>-<carpeta>/
# Solo copia los artefactos de la versión actual (tauri.conf.json); el
# staging se vacía antes para no traer builds anteriores.
cloud-build run --pull .cache-bundle/ -- \
  'python3 scripts/dependency_manager.py place-external \
   && fnm use 20 && npm run build \
   && v=$(node -p "require(\"./src-tauri/tauri.conf.json\").version") \
   && b="${CARGO_TARGET_DIR:-target}/release/bundle" \
   && rm -rf .cache-bundle && mkdir -p .cache-bundle \
   && cp "$b"/appimage/*_"$v"_*.AppImage "$b"/deb/*_"$v"_*.deb .cache-bundle/'
```

`--pull` acepta rutas relativas al directorio del comando o absolutas en la VM.
Solo trae artefactos si el comando terminó bien.

## Qué conviene mandar a la VM

| Trabajo | Dónde |
|---|---|
| `cargo check`/`clippy`/`nextest` completos, builds en frío de un carril nuevo | VM |
| Build de producción (AppImage/DEB) | VM, con `--pull` |
| `cargo check` incremental de un archivo, `vue-tsc` de un cambio pequeño | local (el viaje de rsync no compensa) |
| `npm run dev` / pruebas manuales con la app abierta | local (la VM no tiene pantalla) |
| Builds de Windows | fuera de alcance de esta VM (CI `windows-latest`) |
