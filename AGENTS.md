# AGENTS.md

Mapa para agentes que trabajan en este repo. Es el único fichero de orientación:
no dupliques su contenido en otros sitios.

## Qué es

App de escritorio (Tauri 2) para sincronizar y descargar música. Cinco superficies:

| Superficie | Ruta | Lenguaje |
|---|---|---|
| Núcleo, comandos IPC y servicios | `src-tauri/src/` | Rust |
| Crates del workspace | `crates/` | Rust |
| Interfaz | `ui/src/` | Vue 3 + TypeScript |
| Puentes de proveedores | `scripts/services/` | Python |
| Esquema | `src-tauri/migrations/` | SQL (SQLx) |

## Comandos deterministas

Desde la raíz. El target de Rust va **fuera del repo** y es **uno por
checkout**: `/tmp` es un tmpfs de 12 GB en esta máquina y un target compartido
entre worktrees inventa errores de tipos de otro árbol
(`docs/agents/wiki/entorno.md`).
**Por defecto, las puertas completas y los builds de producción corren en la VM
de compilación** con `cloud-build run -- '<comando>'` (solo builds, sin agentes),
con las recetas de `docs/agents/cloud-build.md`. Esto incluye `check`/`clippy`/
`nextest`/doctests de abajo, la suite sin red, el build de la UI y el AppImage.
En local solo van el `cargo check` incremental de un cambio pequeño, `cargo fmt`,
`npm run dev` y el plan B si `cloud-build` falla dos veces seguidas. El reporte
dice dónde corrió cada puerta. El bloque de abajo es la lista de puertas, no una
orden de correrlas en local.
`docs/agents/compilacion.md` explica cómo compartir lo compilado entre worktrees
con `sccache` (opcional) y guarda las medidas del perfil de release.

```bash
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/.cache/syncify-target-$(basename "$PWD")}"
cargo check --workspace --all-targets --locked   # solo local; CI valida con cargo clippy estricto
cargo clippy --workspace --all-targets --locked --features syncify-tauri/test-helpers -- -D warnings
cargo fmt --all -- --check
cargo nextest run --workspace --locked --no-fail-fast --features syncify-tauri/test-helpers   # 26 objetivos de test: recuento real
python3 scripts/ci/run_doctests_if_present.py   # nextest no corre doctests; solo ejecuta cargo test --doc si hay doctests ejecutables
cargo test --locked --features syncify-tauri/test-helpers --test batch_50_audit_test -- --test-threads=1
npm --prefix ui run build && npm --prefix ui run test:run                  # 336 ficheros de test UI
npm --prefix ui run lint                                                   # eslint (ui/eslint.config.js + ui/scripts/eslint-ratchet.mjs): Vue + @eslint/js + typescript-eslint, suelos bidireccionales por regla y ámbito (no-explicit-any: production=139, test=214, scripts=22; total=375)
ruff check scripts tools                                                  # ruff==0.17.7, ruff.toml: E9 + F + UP
.venv/bin/python -m unittest discover -s scripts/tests                    # 530 tests (2 skipped)

```

Sin `--features syncify-tauri/test-helpers` (la que pasa CI) las suites de
integración que la piden se saltan sin avisar.

Los ficheros de `src-tauri/tests/` (y los crates con múltiples tests de
integración bajo `crates/*/tests/`) no son binarios sueltos: son módulos de
suites en `tests/suites/`. Un fichero nuevo se declara en su suite; para correr
uno solo: `cargo nextest run -p syncify-tauri --features test-helpers -E 'test(/^mi_test::/)'`
(`src-tauri/tests/README.md`). Para marcar tests lentos igual que en CI
(`.config/nextest.toml`), pasa `--profile ci`:
`cargo nextest run --workspace --locked --profile ci --no-fail-fast --features syncify-tauri/test-helpers`.

Todo corre sin red salvo los 15 tests `#[ignore]`, que necesitan servicios reales.
No los des-ignores en CI ni añadas `--skip`. La pata Ubuntu del CI lo comprueba:
corre la suite en un namespace sin red (`unshare -rn`, solo loopback), así que un
test que salga a la red sin `#[ignore]` falla ahí. En local:
`unshare -rn sh -c 'ip link set lo up && exec cargo nextest run --workspace --locked --offline --features syncify-tauri/test-helpers'`
tras compilar con red.

### Cifras del AGENTS.md

Los recuentos de arriba los mide la puerta, no la memoria: tras mergear la
rama del lote y antes del push final, `tools/update-agents-claims.sh` los deja
en lo medido. Mide las cinco cifras antes de escribir; si no puede medir, sale
2 sin tocar el fichero. `--check` no escribe y sale 1 si alguna está obsoleta.
La medida y los patrones viven en `scripts/agents_claims.py`, que comparte con
`scripts/tests/test_agents_claims.py`: no hay dos copias que se separen. No
edites esas líneas a mano.

### CI por rama

Un PR de carril a `wave/*` ejecuta Rust y E2E solo en Ubuntu; Frontend y Python
mantienen sus dos patas y Docs corre sus tres puertas. Las patas
`windows-latest` de Rust (`scripts/ci/rust_matrix.py`) y E2E
(`scripts/ci/e2e_scope.py`) se reservan para `push` a `main` y PRs con base
`main`, donde sus contextos (`E2E (Linux · Xvfb · sin red)` y
`E2E (Windows · WebView2)` además de los 6 de `ci.yml`) son checks requeridos
con `strict=true`. En PRs que no tocan código de la app ni `scripts/e2e/`, los
jobs E2E terminan en verde rápido sin compilar ni levantar Xvfb/WebView2. El job
Docs también se ejecuta cuando cambian rutas de código UI o Rust (`ui/**`,
`src-tauri/**`, `crates/**`, `Cargo.toml`) además de ediciones de documentación,
para validar cifras y referencias antes del merge, y mide el árbol del head del
PR, no el merge con la base, para que una base que avanza no invalide los
recuentos de un carril (#368). El consolidado a `main` es la red final: corre
la matriz completa sobre el árbol fusionado.

### Puerta previa al push

`tools/prepush-check.sh` adelanta a la máquina local el veredicto de CI:
fmt + clippy con las mismas banderas de arriba (~2 min en caliente);
`--with-tests` añade la suite completa. Si el diff contra el upstream solo
toca docs, salta cargo y corre las puertas de docs (consistencia, claims,
ratchets y freeze de audio); `--force` anula el salto. Las exportaciones específicas de la máquina (p. ej. `PKG_CONFIG_PATH`
para OpenSSL) van en el entorno, no en el script. Los hooks versionados del
repo (`.githooks/pre-commit` y `.githooks/pre-push`) se activan por clon con
`git config core.hooksPath .githooks`.
`tools/doctor.sh` resuelve la raíz del repo y comprueba los prerrequisitos
locales de paridad con CI (`cargo`, `rustc` fijado en `rust-toolchain.toml` con
`clippy` y `rustfmt`, `cargo-nextest`, webkit, OpenSSL, `flac`, `ffmpeg`,
`.venv`, `ruff==0.17.7`, `node` 20 y `npm`, `node_modules`, `ui/node_modules`,
`ui/dist` y `git config core.hooksPath`), avisa si el target cae en tmpfs o lo
comparte otro worktree, y dice qué puertas quedarán solo para CI.

`tools/lane-setup.sh <worktree>` enlaza `ui/node_modules`, `.venv` y
`node_modules` desde el checkout principal y construye `ui/dist` si falta;
`tools/lane-prune.sh` (dry-run por defecto) lista los worktrees ya fusionados
en `origin/main` y `--apply` los elimina junto con su target.

### Mutation testing

`tools/mutants.sh` pasa cargo-mutants (versión fijada 25.3.1) por los crates de
dominio. Para cada crate, `scripts/ci/mutants_gate.py` compara la puntuación
(cazados / (cazados + supervivientes)) con el suelo de
`scripts/ci/mutants_baseline.json`, que solo sube.

El informe `MUTANTS.md` lista los mutantes que sobreviven: son los tests que
faltan. `--in-diff` mira solo las líneas cambiadas frente a `origin/main`.
Corre cada noche en `.github/workflows/mutants.yml`.

### Verificación manual

`tools/prueba-limpia.sh` arranca la app con `npm run dev` (`tauri dev`), fija
`RUST_LOG=info` y `RUST_BACKTRACE=1`, y duplica la salida a
`~/.local/state/syncify-manual-test/`: el log de terminal y, vía
`SYNCIFY_LOG_DIR`, los logs nativos de la app. Cerrar la app termina la captura.

No versiones ni compartas esos logs: pueden contener cuentas y biblioteca.
`SYNCIFY_REPO` apunta el script a otro clon.

### Depurar un fallo reportado

`tools/debug-run.sh --problem "…"` reproduce con todos los crates en DEBUG y
deja una instantánea al cerrar; `tools/debug-snapshot.sh` la saca del estado
actual (logs, BD en solo lectura, censo de descargas; todo redactado) en
`~/.local/state/syncify-debug/`. Flujo y mapa síntoma → código:
`docs/agents/debug.md`.

### Pruebas e2e

`tools/e2e.sh` compila la app con `--features e2e` y ejecuta los escenarios de
`scripts/e2e/scenarios/` sobre la app real. Cada uno corre en una sesión
aislada: HOME desechable, Xvfb, D-Bus privado y sin red. Así un agente puede
hacer clic, leer la UI, capturar la ventana y comprobar la BD sin que nadie
abra la app. Un fallo reportado se convierte en un escenario.

Guía, protocolo del puente y límites: `docs/agents/e2e.md`. El feature `e2e`
no entra nunca en un build de release.

## Congelación de beta (desde el 2026-12-02)

Hasta la 1.0 solo se trabaja en los issues del milestone «Beta exit»: los
fallos que rompen un recorrido de la salida de beta (ADR-0002, enmienda
2026-12-02; checklist en `docs/CHECKLIST_SALIDA_BETA.md`).

- Antes de empezar algo, comprueba que está en el milestone. Si no, no se
  implementa: se abre o se etiqueta `post-beta` y se sigue.
- Un arreglo lleva un test que reproduce el fallo y cambia solo lo necesario.
  Nada de mejoras de paso, refactors ni «hay una forma mejor» en el mismo PR:
  eso es un issue `post-beta`.
- Deezer, SoundCloud, Apple Music, la capa de decisiones con modelo (Jev) y la
  optimización del flujo de descargas (DLX/DFL) son `post-beta`.

## Decisiones del dueño

- Las decisiones y el contexto de un trabajo se suben al repo en cuanto se
  toman, no se quedan en el chat: reglas de producto en un ADR (las del cierre
  de beta, en `docs/adr/0027-decisiones-del-dueno-cierre-beta.md`), reglas
  visuales en `docs/design-system.md` y el relevo en `docs/historico/`.
- Un arreglo repara lo roto; no quita funciones (ADR-0027, sección 9).
- Un PR terminado se fusiona a `main` en cuanto sus checks están en verde, sin
  volver a preguntar (dueño, 2026-12-23: «Quiero que siempre vayas fusionando
  todo en main para irlo probando»).

## Puertas que no se relajan

El repo se vigila a sí mismo; si una falla, el fallo es el mensaje:

| Puerta | Protege |
|---|---|
| `src-tauri/tests/dead_commands_hygiene_test.rs` | IPC sin contrato: comandos registrados que nadie invoca, y comandos que la UI invoca y no existen |
| `ui/src/__tests__/api/tauri_events_symmetry.spec.ts` | Simetría de eventos emitidos y escuchados |
| `scripts/tests/test_docs_consistency.py` | Que las docs no citen ficheros o ramas inexistentes |
| `scripts/tests/test_readme_claims.py` | Cifras del README contra el árbol real |
| `scripts/tests/test_agents_claims.py` | Cifras del AGENTS.md contra el árbol real (objetivos cargo, ficheros de test UI, tests Python, `#[ignore]`); `tools/update-agents-claims.sh` reescribe lo medido |
| `scripts/tests/test_dead_code_allow_ratchet.py` | `#![allow(dead_code)]` de módulos de producción contra el suelo 0 (adopción de `account_refresh` aterrizada en #342) |
| `scripts/tests/test_allow_and_copy_ratchets.py` | Suelos que solo bajan: `#[allow(` en Rust de producción y `toContain(` con texto literal en specs de vistas (#259; se recalculan tras #254/#256) |
| `scripts/tests/test_tracked_artifact_hygiene.py` | Artefactos generados que no deben estar versionados |

Arregla la causa: no añadas excepciones a esas listas, no pongas
`#[allow(dead_code)]` en un `#[tauri::command]` y no cambies una aserción para
que pase.

## Minas

- **Migraciones aplicadas:** nunca edites una migración existente ni reutilices su
  número. Una BD `:memory:` recién migrada **no** demuestra que el upgrade funcione.
- **Datos personales:** no toques `~/.local/share/com.syncify.app`, la biblioteca de
  música ni las descargas reales. Usa fixtures desechables y BD `:memory:`.
- **Ruta de reproducción retirada (ya eliminada):** el motor nativo `player_load_track`
  sustituyó a `resolve_playback_source` y al protocolo `syncify-media://`, que se
  borraron (C-19 en `docs/Deuda_Tecnica_y_UX.md`). `commands/playback.rs` conserva
  solo la escucha local (`record_local_play`).
- **Escrituras silenciosas:** hay ~19 `let _ = sqlx::query(...)` en producción (18 ya
  propagan con `map_err(..)?` y 1 está dentro de un bloque comentado de `main.rs`, sin
  efecto en ejecución; el registro D-06 de `docs/Deuda_Tecnica_y_UX.md` lleva el
  ratchet y no debe subir): una escritura puede fallar y la transacción confirmar sin
  rastro. Si tocas una, propaga el error o registra con `tracing::warn!`.
- **Entorno:** `.venv`, `node_modules` y los lockfiles son el entorno; no los
  regeneres sin motivo. `src-tauri/gen/` no está en el árbol: no lo recrees.

## Dónde está el código

- `src-tauri/src/cmd_utils.rs` es el módulo profundo del repo: resolución de
  herramientas, entorno de los puentes Python y timeouts tras una sola interfaz.
  Úsalo en vez de construir `Command` a mano.
- `src-tauri/src/db.rs` monta el pool y las migraciones. El `generate_handler!` con
  todos los comandos está en `src-tauri/src/main.rs`.
- **Evita** `src-tauri/src/commands/service.rs` (~9,4k líneas; ahí vive el orquestador
  `perform_sync_service_with_emitter_inner`) y `src-tauri/src/download/qobuz.rs`
  (~4,1k líneas; ahí vive `resolve_token_for_account`): ahí un cambio se vuelve
  invisible. Si hay que tocarlos, tests de caracterización delante.
- `crates/README.md` explica qué hace cada crate del workspace.
- `ui/src/api/` es la única puerta a Rust desde la UI: cada comando tiene su wrapper.
  No llames a `invoke` desde una vista; así nació el bug de `set_max_concurrency`.

## Más contexto

- `docs/README.md` (y `docs/README.en.md`): índice completo de la documentación,
  con qué fichero es la referencia vigente de qué.
- `GLOSSARY.md`: vocabulario de dominio (track vs. track source vs. edición,
  y los dos sentidos de «migración»).
- `docs/adr/*.md`: decisiones de alcance y arquitectura.
- `docs/Deuda_Tecnica_y_UX.md`: deuda conocida y su prioridad.
- `docs/features/`: comportamiento por área (reproductor, biblioteca, descargas).
- Registros vivos en `docs/`: la Deuda, las colas `docs/COLA_*.md` y
  `docs/PLAN_MEJORA_POST_BETA.md`; el ledger de ajustes es
  `docs/auditoria/matriz-ajustes.md`. En `docs/historico/` está el registro
  fechado (handoffs, Errores-Pruebas, perf, release notes): evidencia, **no**
  estado actual.
- `README.md` §"Building from source" y §"Verification and limitations": lo que
  **no** está verificado en escritorio real (GUI, audio, bandeja, MPRIS/D-Bus, red viva).

## Agent skills

### Issue tracker

Los issues viven en GitHub Issues de `MadManJohnSmith/Syncify`, vía la CLI
`gh`. Ver `docs/agents/issue-tracker.md`.

### Triage labels

Cinco roles canónicos con la etiqueta igual a su nombre (`needs-triage`,
`needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`). Ver
`docs/agents/triage-labels.md`.

### Domain docs

**single-context**: un `GLOSSARY.md` en la raíz y las decisiones en
`docs/adr/*.md`. Ver `docs/agents/domain.md`.

### Wiki del agente

Memoria operativa entre sesiones del jefe de gabinete en `docs/agents/wiki/`
(entrada por `docs/agents/wiki/index.md`). Claims fechados con cita de
fuente, nunca estado actual; el estado canónico sigue en el tracker y en
`docs/auditoria/matriz-ajustes.md`.
