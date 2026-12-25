# ADR-0026 — Capa de decisiones tipadas: motores opcionales, la señal no decide

**Estado:** propuesto · **Fecha:** 2026-11-30
**Origen:** sesión de producto con el propietario (2026-11-30). Se partió de la
detección de duplicados sin clave fuerte y se amplió a otras familias de
decisión. El propietario aprobó el corte: lo determinista antes del cierre de
la beta, lo que necesita modelo después.
**Spec:** `docs/features/decisiones-tipadas.md`.

## Contexto

La identidad y la deduplicación de Syncify son deterministas y conservadoras:

- Los duplicados se agrupan solo por clave fuerte: ISRC canónico o huella
  acústica idéntica (`src-tauri/migrations/0131_track_duplicate_clusters.sql`).
  Título y artista nunca agrupan solos. La fusión es manual y reversible
  (`src-tauri/src/services/track_duplicates.rs`).
- El sync enlaza por ISRC y, sin él, por artista + título + duración ±2 s; lo
  ambiguo va a `track_identity_reviews`
  (`src-tauri/src/services/track_identity.rs`, migración 0115).
- La selección de edición (ADR-0003) no confirma identidad por descubrimiento:
  conflicto o cobertura parcial van a revisión.

Ya existen colas humanas que guardan cada decisión resuelta:

| Cola | Dónde | Decisiones guardadas |
|---|---|---|
| Identidad ambigua | `src-tauri/migrations/0115_track_identity_reviews.sql` | `resolved_merged`, `resolved_separate`, `dismissed` |
| Metadatos en conflicto | `src-tauri/migrations/0126_metadata_reviews.sql` | `resolved_local`, `resolved_provider` |
| Ediciones | `src-tauri/migrations/0097_edition_identity.sql` | `validation_status` con `needs_review` |
| Conflictos de playlists | `src-tauri/migrations/0120_playlist_conflict_modes.sql` | modo elegido por conflicto |
| Fusiones de duplicados | `src-tauri/migrations/0131_track_duplicate_clusters.sql` | fusiones aplicadas y deshechas; **no hay «no es duplicado»** |

Quedan sin cubrir:

- la zona gris sin clave fuerte;
- artistas homónimos colapsados por la identidad de respaldo `artists.name`
  sin distinguir mayúsculas (ADR-0001);
- variantes de versión (directo, karaoke, cover, sped up…) que hoy se detectan
  con subcadenas;
- colas que se revisan en orden de llegada.

Un *decision model* (System One) no genera texto. Recibe un estado
estructurado y preguntas tipadas (`choice`, `noul`, `score`) y devuelve
probabilidades en una pasada. Puede correr en local (un paquete Python o un
servidor en localhost) o alojado, pagando con una API key.

## Decisión

1. **Un puerto único de decisiones** con cuatro motores intercambiables:
   - **ninguno**: es el valor por defecto, y la app está completa sin modelo;
   - **local**;
   - **endpoint en la red del usuario**, por ejemplo un servidor de casa;
   - **API alojada con key**.

   Las preguntas y el estado son los mismos para los cuatro.
2. **La señal no decide.** El modelo nunca fusiona, borra, descarga ni
   confirma identidad. Ordena colas, propone y marca para revisión; decide una
   regla determinista o una persona. La fusión sigue siendo manual y
   reversible.
3. **El estado lo construye el código.** Lleva campos tipados y categorías ya
   calculadas: deltas de duración, tokens de variante, coincidencias de clave.
   Nunca lleva rutas de fichero, cuentas, correos ni tokens. La aritmética
   (tolerancias, conteos, fechas, comparaciones de calidad) queda en el código.
4. **Fallo o abstención no es una decisión.**
   - Una llamada fallida, `insufficient_evidence` o una abstención del motor
     dejan el ítem sin señal o en revisión.
   - Nunca se sustituye el juicio por un LLM de chat.
   - Nunca se pasa de un motor local a uno alojado si el usuario no lo activó.
5. **Un motor alojado requiere consentimiento explícito y control de gasto.**
   - Se activa por familia de preguntas, con un ejemplo real de lo que se
     enviará.
   - La clave vive en el keyring, como las demás credenciales
     (`src-tauri/src/crypto.rs`), y se redacta en logs e instantáneas.
   - El código estima el coste antes de correr y hay un tope mensual.
   - Hay una caché por (hash de la entrada, `question_hash`, modelo resuelto)
     para no pagar dos veces la misma pregunta.
6. **La calibración es por motor y por versión fijada del modelo.**
   - Cada resultado guarda el motor, el modelo resuelto (no el alias) y el
     `question_hash`. Cambiar cualquiera de los tres invalida los umbrales.
   - Los umbrales iniciales del proveedor no se publican como política.
7. **Cada familia se adopta con evidencia.**
   - Arranca en modo sombra: registra señales y no muestra nada.
   - Solo se hace visible cuando supera su línea base determinista sobre
     decisiones humanas reales, con la métrica registrada antes de medir.
   - El protocolo está en el spec.
8. **Ejecución local:**
   - por un puente Python bajo el contrato de ADR-0021
     (`src-tauri/src/cmd_utils.rs`), o por HTTP a localhost o a la red local;
   - el modelo no va en el bundle: se descarga bajo demanda, con checksum y
     versión fijada.
9. **Tests sin red.** La lógica se prueba contra un servidor falso en loopback.
   Las llamadas a un motor real llevan `#[ignore]` y no entran en CI.
10. **Alcance (ADR-0002).** Todo lo que necesita un modelo es post-beta. Antes
    del cierre solo entran las piezas deterministas `DT-A`…`DT-C` del spec, y
    `DT-D`/`DT-E` si hay holgura. Ver la enmienda del 2026-11-30 en ADR-0002.

## Alternativas descartadas

- **Fusionar automáticamente por encima de un umbral.** Un error de identidad
  silencioso es el más caro de la app, aunque se pueda deshacer, y ADR-0003 es
  conservador a propósito.
- **Solo motor alojado.** La biblioteca es un dato personal y no todos aceptan
  enviarla fuera.
- **Solo motor local.** Deja fuera las máquinas modestas. El propietario quiere
  que pagar sea una opción.
- **Un LLM de chat generativo.** No está calibrado, es caro, su salida no está
  tipada y no se puede medir contra un umbral.
- **Meterlo en la beta.** Contradice ADR-0002, y sin decisiones humanas
  acumuladas no hay con qué calibrar.

## Consecuencias

- Aparece superficie nueva post-beta: ajustes de motor, consentimiento y coste.
  También deuda de soporte en Windows y Linux para el motor local.
- Las colas humanas existentes pasan a ser la fuente de etiquetas. Ninguna poda
  puede borrar decisiones resueltas fuera del reset explícito (`DT-C`).
- El trabajo diferido queda registrado en `docs/PLAN_MEJORA_POST_BETA.md`,
  grupo F.
- La auditoría del 2026-12-25 (en el spec) señala cuatro huecos antes de
  integrar un modelo: regla de complemento, criterio de medida, etiquetas e
  idiomas. Sus cambios son propuestas pendientes de decisión.
