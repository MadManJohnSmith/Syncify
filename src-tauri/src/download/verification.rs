//! D05 (#117): verificación de entrega antes de `complete`.
//!
//! El «completado» que solo comprueba que el fichero existe y no está vacío
//! dejaba pasar entregas truncadas o mal etiquetadas. Este gate relee el
//! fichero físico ANTES de que el worker promueva la fila y escriba el ledger:
//!
//! - el fichero existe, es regular y no está vacío (lo comprueba el llamador;
//!   aquí se re-verifica por ser la precondition del resto);
//! - la duración física (STREAMINFO / MP4) está dentro de una tolerancia
//!   respecto a la duración del catálogo;
//! - los tags releídos (título, artista, álbum, disco, pista) corroboran el
//!   catálogo; el título y el artista se comparan con las reglas de #607
//!   (calificativos de edición, prefijo de rol «Compositor:», alias
//!   documentados, crédito inicial del catálogo), no con igualdad literal;
//!   #796 añade el apoyo de la versión (corchetes, paréntesis, guion), los
//!   diacríticos y el crédito como conjunto de artistas, y deja que un ISRC
//!   coincidente acredite un título sin el sufijo de versión del catálogo o un
//!   alias de artista;
//! - la portada es válida (datos presentes con magia JPEG/PNG) cuando el
//!   usuario pidió incrustarla.
//!
//! Si el gate falla, el worker marca un fallo de verificación y NO escribe el
//! ledger de `downloads`: un fichero que no pasa la verificación no entra en
//! la biblioteca.
//!
//! Alcance honesto de los formatos: FLAC se verifica completo (metaflac).
//! M4A/AAC se verifica con `mp4ameta`. MP3 se lee con el escritor ID3v2
//! compartido (`download/id3_writer.rs`, D16): sus tags y portada son
//! evidencia desde que existe lector, y un MP3 sin tags falla los checks que
//! el catálogo declara. La duración MP3 sigue sin lector aquí (`audio_inspector`
//! no la calcula), así que ese check se salta por falta de evidencia.
//!
//! #338: «falta de lector» y «lectura fallida» dejan de confundirse. Para un
//! formato con lector (FLAC/M4A/MP3) un fichero no vacío que el lector no puede
//! parsear es un fallo cerrado del gate, no un check saltado.
//!
//! Límite conocido de la duración: sale de la cabecera (STREAMINFO / mvhd), así
//! que un fichero cortado por la cola conserva la duración completa y este
//! check no lo detecta. Lo que sí detecta: un fichero con cabecera propia más
//! corta que el catálogo (preview, edición o pista equivocadas). Si no hay
//! ninguna duración física el check se salta por falta de evidencia; bajo
//! política estricta el worker sí rechaza la reinspección fallida en vez de
//! creer la calidad anunciada. La corroboración de longitud decodificable queda
//! fuera porque duplicaría un decode completo por pista; el árbol ya tiene el
//! verificador (`syncify_flac_writer::verify_flac_integrity_stream`: MD5 PCM de
//! STREAMINFO o decode-check), pero su coste por pista debe medirse antes de
//! cablearlo al gate. El test `characterization_header_duration_cannot_detect_tail_truncation`
//! fija el límite y `shorter_header_detects_preview_or_wrong_file` el caso
//! cubierto.

use std::path::Path;

use crate::download::resolver::ReleaseKind;
use syncify_core_domain::byte_validators::AudioByteValidator;
use syncify_core_domain::byte_validators::WebpByteValidator;
use syncify_flac_writer::MAX_EMBEDDED_ANIMATED_WEBP_BYTES;

/// Tolerancia de duración fijada por el test de este ticket (issue #117):
/// ±2 s entre la duración física y la del catálogo.
pub const DURATION_TOLERANCE_SECS: f64 = 2.0;

/// Diferencia de duración que dos servicios pueden dar a la misma grabación (mismo
/// ISRC) por máster o silencio: los ±10 s de las búsquedas por ISRC
/// ([`IDENTITY_DURATION_TOLERANCE_MS`]), y en una pista corta no más del 10 %,
/// porque ahí 10 s ya son otro montaje.
///
/// [`IDENTITY_DURATION_TOLERANCE_MS`]: crate::download::identity::IDENTITY_DURATION_TOLERANCE_MS
fn same_isrc_duration_tolerance_secs(catalog_secs: f64) -> f64 {
    let max_secs = crate::download::identity::IDENTITY_DURATION_TOLERANCE_MS as f64 / 1000.0;
    (catalog_secs * 0.10).clamp(DURATION_TOLERANCE_SECS, max_secs)
}

/// Duración de una entrega a la que el trimmer (TASK-76) pudo quitar silencio
/// antes del gate. El recorte se descuenta exacto; nunca ensancha la tolerancia.
#[derive(Debug, Clone, Copy)]
struct DeliveredDuration {
    /// La del fichero tal como está ahora.
    file_secs: f64,
    /// Lo que quitó el trimmer; 0 si no recortó.
    trimmed_secs: f64,
}

impl DeliveredDuration {
    /// La del fichero que mandó el proveedor, antes del recorte.
    fn as_delivered(self) -> f64 {
        self.file_secs + self.trimmed_secs
    }

    /// ¿Dura lo que dice el catálogo? Vale el fichero entregado o el recortado:
    /// el catálogo puede venir de un servicio que publica la grabación sin ese
    /// silencio.
    fn matches_catalog(self, catalog_secs: f64) -> bool {
        [self.as_delivered(), self.file_secs]
            .iter()
            .any(|secs| (secs - catalog_secs).abs() <= DURATION_TOLERANCE_SECS)
    }

    /// ¿Dura lo que la API declara para el ítem? La API describe el fichero que
    /// manda, así que solo cuenta la duración entregada.
    fn matches_item(self, declared_secs: f64) -> bool {
        declared_secs > 0.0
            && (self.as_delivered() - declared_secs).abs() <= DURATION_TOLERANCE_SECS
    }
}

/// Lo que el catálogo promete para la entrega.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExpectedDelivery {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub track_number: Option<i64>,
    pub disc_number: Option<i64>,
    /// ISRC que el catálogo declara para la grabación; `None` = desconocido.
    pub isrc: Option<String>,
    /// Duración del catálogo en ms; `None` o 0 = desconocida (no se compara).
    pub catalog_duration_ms: Option<i64>,
}

/// Lo que el fichero entregado declara tras releerlo.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DeliveredTags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub track_number: Option<i64>,
    pub disc_number: Option<i64>,
    /// ISRC escrito en el fichero; `None` = el formato/tag no lo declara.
    pub isrc: Option<String>,
    /// Portada frontal presente con datos no vacíos y magia JPEG/PNG.
    pub has_valid_cover: bool,
}

/// #627: evidencia del ítem que el proveedor entregó, tomada de la respuesta
/// de su API y no de la petición. El gate la usa para distinguir una entrega
/// de la misma grabación desde otro release (preferencia de edición) de una
/// entrega que solo coincide en la fila del catálogo.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DeliveredItemEvidence {
    pub isrc: Option<String>,
    pub album: Option<String>,
    /// Qué es ese release según la API (#664).
    pub release_kind: ReleaseKind,
    /// Duración que la API declara para ese ítem, en segundos.
    pub duration_secs: Option<f64>,
}

/// #860: el ítem que el refinamiento de compilaciones (#830) eligió como
/// lanzamiento original, tal como lo entregó el proveedor.
#[derive(Debug, Clone, PartialEq)]
pub struct ChosenOriginal {
    pub title: String,
    pub album: String,
    pub track_number: Option<i64>,
    pub isrc: Option<String>,
    /// Artista que la API atribuyó a la entrega (#881). La excepción de ISRC
    /// distinto exige que coincida con el artista esperado.
    pub artist: Option<String>,
    /// Duración física del fichero entregado en segundos, antes de recortarle
    /// silencio (#881). La excepción
    /// de ISRC distinto exige que el catálogo y la física se conozcan y difieran
    /// como mucho ±2 s.
    pub duration_secs: Option<f64>,
}

/// #860: lo que se espera de una entrega cuya fuente es el lanzamiento original
/// de una pista de compilación. Álbum, número de pista e ISRC se comprueban
/// contra el ítem elegido, no contra la fila de la compilación (que difiere en
/// los tres por construcción).
///
/// La identidad de la grabación frente al catálogo se acepta con ISRC igual o
/// con la regla determinista: mismo título sin calificativo de otra toma («Live»,
/// «Acoustic», «Remix», «Mono», «Edit», «Demo»…), duración de catálogo y física
/// conocidas a ±2 s y artista entregado coincidente. Sin ISRC igual ni esas
/// tres pruebas se devuelve el esperado intacto y la entrega falla como siempre.
pub fn expected_for_original_release(
    expected: &ExpectedDelivery,
    chosen: &ChosenOriginal,
) -> ExpectedDelivery {
    let catalog_isrc = expected.isrc.as_deref().and_then(normalized_isrc);
    let chosen_isrc = chosen.isrc.as_deref().and_then(normalized_isrc);
    let same_isrc = matches!((&catalog_isrc, &chosen_isrc), (Some(a), Some(b)) if a == b);
    let same_take =
        crate::download::identity::same_release_title(chosen.title.trim(), expected.title.trim());
    // #881: un ISRC distinto no se reescribe solo porque el título coincida.
    // La toma pedida debe estar corroborada por duración conocida (±2 s) y por
    // el artista entregado (con la normalización de alias ya existente).
    let catalog_duration = non_zero_catalog_duration(expected);
    let physical_duration = chosen
        .duration_secs
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0);
    let duration_agrees = matches!(
        (catalog_duration, physical_duration),
        (Some(catalog_ms), Some(physical))
            if (physical - catalog_ms as f64 / 1000.0).abs() <= DURATION_TOLERANCE_SECS
    );
    let artist_agrees = chosen
        .artist
        .as_deref()
        .map(str::trim)
        .filter(|artist| !artist.is_empty())
        .is_some_and(|artist| artists_match(artist, expected.artist.trim()));
    let same_recording = same_take && duration_agrees && artist_agrees;
    let album = chosen.album.trim();
    if album.is_empty() || !(same_isrc || same_recording) {
        return expected.clone();
    }
    ExpectedDelivery {
        album: Some(album.to_string()),
        track_number: chosen.track_number.filter(|number| *number > 0),
        disc_number: None,
        isrc: chosen_isrc,
        ..expected.clone()
    }
}

/// #871: la regla de [`expected_for_original_release`] para cualquier entrega
/// cuyo álbum de catálogo es una compilación o «Various Artists», sea cual sea
/// la ruta que produjo el plan (refinamiento, resolución viva por ISRC o fuente
/// bloqueada). Si el ítem entregado es del mismo álbum que el catálogo no hay
/// otro lanzamiento que corroborar y el esperado queda intacto: álbum y pista
/// del catálogo siguen siendo gates. La identidad de la grabación se exige igual
/// que en #860 (ISRC igual, o mismo título sin calificativo de otra toma y
/// duración física a ±2 s).
pub fn expected_for_compilation_catalog(
    expected: &ExpectedDelivery,
    chosen: &ChosenOriginal,
) -> ExpectedDelivery {
    let delivered_album = chosen.album.trim();
    let catalog_album = expected.album.as_deref().map(str::trim).unwrap_or_default();
    if !delivered_album.is_empty()
        && !catalog_album.is_empty()
        && same_album(delivered_album, catalog_album)
    {
        return expected.clone();
    }
    expected_for_original_release(expected, chosen)
}

/// Evidencia de una sola verificación de entrega. El worker reutiliza la
/// instantánea física para calidad estricta y persistencia sin releer el FLAC.
#[derive(Debug, Clone, PartialEq)]
pub struct VerifiedDelivery {
    pub delivered: DeliveredTags,
    pub physical: Option<crate::download::audio_inspector::PhysicalAudioMetadata>,
    /// Número de lecturas de parser realizadas para obtener tags y métricas.
    /// FLAC/M4A/MP3 con lector hacen una sola; un formato sin lector puede hacer
    /// cero o una inspección física de fallback.
    pub parser_reads: u8,
}

/// #627: el gate distingue un rechazo de una revisión manual. ED-04 exige que
/// una diferencia de identidad no se acepte ni se rechace en silencio: se
/// conserva su evidencia y el worker la deja en la cola de revisión (conflicto
/// de identidad) cuando ningún otro candidato pasa el gate.
#[derive(Debug, Clone, PartialEq)]
pub enum DeliveryFailure {
    /// La evidencia contradice la entrega: se rechaza y se cuarentena.
    Rejected(Vec<String>),
    /// Falta evidencia para aceptar o rechazar: revisión manual, si ningún otro
    /// candidato pasa el gate.
    NeedsReview(Vec<String>),
    /// #939 (punto 3): misma pista en otra edición o master. El artista y el
    /// título calificado coinciden y el fichero dura lo que la API declara para
    /// el ítem, pero su ISRC o su duración no son los del catálogo. Se rechaza
    /// igual que `Rejected` (el worker prueba otro candidato), y si no queda
    /// ninguno una persona decide con Keep/Reject en Reviews.
    EditionVariant(Vec<String>),
}

impl DeliveryFailure {
    pub fn failures(&self) -> &[String] {
        match self {
            Self::Rejected(failures)
            | Self::NeedsReview(failures)
            | Self::EditionVariant(failures) => failures,
        }
    }

    pub fn into_failures(self) -> Vec<String> {
        match self {
            Self::Rejected(failures)
            | Self::NeedsReview(failures)
            | Self::EditionVariant(failures) => failures,
        }
    }
}

/// #338: resultado de releer los tags, con la distinción que el gate necesita.
#[derive(Debug, Clone, PartialEq)]
pub enum TagReadOutcome {
    /// El formato tiene lector y la lectura funcionó.
    Readable(DeliveredTags),
    /// El formato no tiene lector en este árbol: falta de evidencia, no fallo.
    /// Con D16 ya solo aplica a extensiones sin lector (p. ej. WAV): MP3 tiene
    /// lector ID3.
    NoReader,
    /// El formato declara lector y la lectura falló (fichero ilegible): el
    /// gate falla cerrado.
    Unreadable(String),
}

/// Verifica la entrega física contra lo que el catálogo promete.
///
/// `require_cover` refleja la preferencia del usuario (embed_artwork): la
/// portada solo se exige cuando se pidió incrustarla. `trimmed_silence_secs` es
/// lo que el trimmer (TASK-76) quitó al fichero antes del gate: se descuenta
/// para comparar la duración entregada, sin ampliar la tolerancia.
///
/// En error devuelve la lista de incumplimientos detectados (uno por check),
/// con mensajes listos para el `error_message` de la fila de cola.
pub fn verify_delivery(
    path: &Path,
    expected: &ExpectedDelivery,
    require_cover: bool,
    trimmed_silence_secs: f64,
) -> Result<DeliveredTags, Vec<String>> {
    verify_delivery_snapshot(
        path,
        expected,
        None,
        require_cover,
        trimmed_silence_secs,
        None,
    )
    .map(|verified| verified.delivered)
    .map_err(DeliveryFailure::into_failures)
}

/// DLX-03: verifica una entrega y devuelve toda la evidencia para no repetir
/// inspecciones en calidad estricta o al escribir el ledger.
///
/// `known_physical` es la instantánea que dejó la reconciliación del resultado.
/// Si existe, esta función solo relee los tags; si no, obtiene tags y métricas
/// de una única lectura del parser para FLAC/M4A/MP3.
pub fn verify_delivery_snapshot(
    path: &Path,
    expected: &ExpectedDelivery,
    item: Option<&DeliveredItemEvidence>,
    require_cover: bool,
    trimmed_silence_secs: f64,
    known_physical: Option<crate::download::audio_inspector::PhysicalAudioMetadata>,
) -> Result<VerifiedDelivery, DeliveryFailure> {
    let mut failures: Vec<String> = Vec::new();
    let mut review: Vec<String> = Vec::new();

    // Precondition re-verificada: existe, es regular y no está vacío.
    let metadata = match std::fs::metadata(path) {
        Ok(m) if m.is_file() && m.len() > 0 => m,
        _ => {
            failures.push(format!(
                "file is missing, not a regular file, or empty at '{}'",
                path.display()
            ));
            return Err(DeliveryFailure::Rejected(failures));
        }
    };

    let (outcome, physical, parser_reads) = if let Some(physical) = known_physical {
        let outcome = read_delivered_tags(path);
        let parser_reads = u8::from(!matches!(outcome, TagReadOutcome::NoReader));
        (outcome, Some(physical), parser_reads)
    } else {
        read_delivery_snapshot(path, metadata.len())
    };
    let delivered_duration = physical
        .as_ref()
        .and_then(|p| p.duration_secs)
        .map(|file_secs| DeliveredDuration {
            file_secs,
            trimmed_secs: trimmed_silence_secs,
        });

    // #338: un formato con lector que no se deja leer es un fallo cerrado, no
    // falta de evidencia. Solo una extensión sin lector se salta.
    let delivered = match outcome {
        TagReadOutcome::Readable(delivered) => {
            verify_tags(
                &delivered,
                expected,
                item,
                delivered_duration,
                &mut failures,
                &mut review,
            );
            if require_cover && !delivered.has_valid_cover {
                failures.push("cover art missing or invalid in the delivered file".to_string());
            }
            delivered
        }
        TagReadOutcome::NoReader => DeliveredTags::default(),
        TagReadOutcome::Unreadable(reason) => {
            failures.push(format!(
                "tags unreadable in a format that declares a reader: {reason}"
            ));
            DeliveredTags::default()
        }
    };

    // Duración física dentro de tolerancia frente al catálogo.
    if let (Some(duration), Some(catalog_ms)) =
        (delivered_duration, non_zero_catalog_duration(expected))
    {
        let catalog_secs = catalog_ms as f64 / 1000.0;
        if !duration.matches_catalog(catalog_secs) {
            let same_isrc_and_whole_file = item_vouches_for_duration(expected, item, duration);
            let gap_secs = (duration.as_delivered() - catalog_secs).abs();
            if same_isrc_and_whole_file
                && gap_secs > same_isrc_duration_tolerance_secs(catalog_secs)
            {
                // El ítem prueba que el fichero está entero, no que sea la toma
                // pedida: los catálogos reutilizan ISRC entre versiones. Tampoco
                // se sabe si la errónea es la duración del catálogo (la del primer
                // servicio que importó la pista), así que decide una persona.
                review.push(format!(
                    "same recording ISRC but the duration needs manual review: delivered {:.1}s vs catalog {:.1}s",
                    duration.as_delivered(),
                    catalog_secs
                ));
            } else if same_isrc_and_whole_file {
                tracing::info!(
                    delivered_secs = duration.as_delivered(),
                    catalog_secs,
                    "[Delivery gate] same ISRC and the file lasts what the provider declares for the item; catalog duration comes from another service, accepted"
                );
            } else {
                let trimmed = if duration.trimmed_secs > 0.0 {
                    format!(", {:.1}s of silence trimmed", duration.trimmed_secs)
                } else {
                    String::new()
                };
                failures.push(format!(
                    "duration out of tolerance: physical {:.1}s vs catalog {:.1}s (allowed ±{:.1}s{trimmed})",
                    duration.as_delivered(),
                    catalog_secs,
                    DURATION_TOLERANCE_SECS
                ));
            }
        }
    }

    if !review.is_empty() {
        // ED-04: la revisión conserva también lo que ya falló; una persona
        // decide con toda la evidencia, no con un error genérico.
        review.extend(failures);
        return Err(DeliveryFailure::NeedsReview(review));
    }
    if failures.is_empty() {
        Ok(VerifiedDelivery {
            delivered,
            physical,
            parser_reads,
        })
    } else if is_edition_variant(&failures, item, delivered_duration) {
        Err(DeliveryFailure::EditionVariant(failures))
    } else {
        Err(DeliveryFailure::Rejected(failures))
    }
}

/// Prefijos de lo que una edición distinta de la misma grabación produce: ISRC
/// o duración frente al catálogo (al menos uno de los dos) y, en una edición
/// con más pistas, otra posición. Cualquier otro incumplimiento (título,
/// artista, álbum, portada, tags ilegibles, ISRC del fichero contra el del
/// ítem…) deja el rechazo como rechazo.
const EDITION_VARIANT_FAILURES: [&str; 2] =
    ["isrc mismatch: delivered item", "duration out of tolerance"];
const EDITION_POSITION_FAILURES: [&str; 2] = ["track number mismatch", "disc number mismatch"];

/// #939 (punto 3): el rechazo es de otra edición, no de un fichero malo.
///
/// Todos los incumplimientos son de ISRC frente al catálogo o de duración
/// frente al catálogo, así que título y artista coincidieron. Y el fichero dura
/// lo que la API declara para el ítem entregado (±tolerancia): un truncado o un
/// avance de 30 s no lo cumplen y siguen siendo un rechazo sin revisión.
fn is_edition_variant(
    failures: &[String],
    item: Option<&DeliveredItemEvidence>,
    duration: Option<DeliveredDuration>,
) -> bool {
    let is_any = |failure: &String, prefixes: &[&str]| {
        prefixes.iter().any(|prefix| failure.starts_with(prefix))
    };
    let only_edition_failures = failures
        .iter()
        .any(|f| is_any(f, &EDITION_VARIANT_FAILURES))
        && failures
            .iter()
            .all(|f| is_any(f, &EDITION_VARIANT_FAILURES) || is_any(f, &EDITION_POSITION_FAILURES));
    let lasts_what_the_api_declares = duration
        .zip(item.and_then(|item| item.duration_secs))
        .is_some_and(|(duration, declared)| duration.matches_item(declared));
    only_edition_failures && lasts_what_the_api_declares
}

/// Una sola lectura del parser produce los tags y las métricas físicas. El
/// camino normal de FLAC/M4A/MP3 no vuelve a llamar al inspector genérico.
fn read_delivery_snapshot(
    path: &Path,
    file_size: u64,
) -> (
    TagReadOutcome,
    Option<crate::download::audio_inspector::PhysicalAudioMetadata>,
    u8,
) {
    use crate::download::audio_inspector::{
        physical_metadata_for_mp3, physical_metadata_from_flac_tag, physical_metadata_from_mp4_tag,
    };

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();

    if ext == "flac" || looks_like_flac(path) {
        return match read_flac_tag(path) {
            Ok(tag) => (
                TagReadOutcome::Readable(delivered_tags_from_flac_tag(&tag)),
                physical_metadata_from_flac_tag(&tag, file_size),
                1,
            ),
            Err(reason) => (TagReadOutcome::Unreadable(reason), None, 1),
        };
    }
    if ext == "m4a" || ext == "aac" || ext == "mp4" {
        return match mp4ameta::Tag::read_from_path(path) {
            Ok(tag) => (
                TagReadOutcome::Readable(delivered_tags_from_mp4_tag(&tag)),
                Some(physical_metadata_from_mp4_tag(&tag, file_size)),
                1,
            ),
            Err(reason) => (
                TagReadOutcome::Unreadable(format!(
                    "mp4ameta cannot parse '{}': {reason}",
                    path.display()
                )),
                None,
                1,
            ),
        };
    }
    if ext == "mp3" || crate::download::id3_writer::is_mp3_file(path) {
        return match read_mp3_tags(path) {
            Ok(tags) => (
                TagReadOutcome::Readable(tags),
                Some(physical_metadata_for_mp3()),
                1,
            ),
            Err(reason) => (TagReadOutcome::Unreadable(reason), None, 1),
        };
    }

    let physical = crate::download::audio_inspector::inspect_physical_audio_file(path);
    let parser_reads = u8::from(physical.is_some());
    (TagReadOutcome::NoReader, physical, parser_reads)
}

/// Solo una duración de catálogo positiva es evidencia. Un `duration_ms = 0`
/// del pipeline significa «desconocida» y no se compara.
fn non_zero_catalog_duration(expected: &ExpectedDelivery) -> Option<i64> {
    expected.catalog_duration_ms.filter(|ms| *ms > 0)
}

/// La duración del catálogo es la del servicio que importó la pista primero, y
/// otro servicio puede publicar la misma grabación con más o menos silencio.
/// Vale la del ítem entregado si su ISRC es el del catálogo y el fichero dura lo
/// que la API declara: una descarga truncada o un avance de 30 s no lo cumplen.
/// Cuánto puede alejarse del catálogo lo dice
/// [`same_isrc_duration_tolerance_secs`].
fn item_vouches_for_duration(
    expected: &ExpectedDelivery,
    item: Option<&DeliveredItemEvidence>,
    duration: DeliveredDuration,
) -> bool {
    let Some(item) = item else { return false };
    let same_isrc = match (
        expected.isrc.as_deref().and_then(normalized_isrc),
        item.isrc.as_deref().and_then(normalized_isrc),
    ) {
        (Some(catalog), Some(delivered)) => catalog == delivered,
        _ => false,
    };
    same_isrc
        && item
            .duration_secs
            .is_some_and(|declared| duration.matches_item(declared))
}

/// Corrobora los tags releídos contra el catálogo. Un tag ausente cuando el
/// catálogo sí lo declara es fallo; el catálogo sin dato no exige nada.
///
/// #627: cuando el ISRC del ítem entregado coincide con el del catálogo y el
/// título calificado también, la entrega es la misma grabación aunque venga de
/// otro release. En ese caso álbum, pista y disco del catálogo no son gates:
/// ED-03 solo los admite como corroboración dentro del mismo release. Si el
/// título calificado discrepa, la evidencia va a revisión (ED-04).
///
/// #796: ese mismo ISRC acredita, además, un título cuyo único hueco es el
/// sufijo de versión que el proveedor guarda aparte, y un artista que es otro
/// alias del crédito del catálogo. Un título que no es el del catálogo más una
/// versión sigue yendo a revisión; un artista distinto sin ISRC, a rechazo.
fn verify_tags(
    delivered: &DeliveredTags,
    expected: &ExpectedDelivery,
    item: Option<&DeliveredItemEvidence>,
    duration: Option<DeliveredDuration>,
    failures: &mut Vec<String>,
    review: &mut Vec<String>,
) {
    // #831: «Celebration» y «Celebration (Deluxe Version)» son el mismo álbum
    // con sufijo de versión, no dos releases.
    let album_mismatch = tag_mismatch(
        delivered.album.as_deref(),
        expected.album.as_deref(),
        "album",
        same_album,
    );

    let catalog_isrc = expected.isrc.as_deref().and_then(normalized_isrc);
    let item_isrc = item
        .and_then(|item| item.isrc.as_deref())
        .and_then(normalized_isrc);
    if let (Some(catalog), Some(item_isrc)) = (&catalog_isrc, &item_isrc) {
        if catalog != item_isrc {
            if same_recording_on_another_edition(delivered, expected, item, duration) {
                // #831: dos ediciones del mismo álbum con ISRC distintos para la
                // misma grabación (título, artista, álbum y duración ±2 s).
                tracing::info!(
                    delivered_isrc = item_isrc.as_str(),
                    catalog_isrc = catalog.as_str(),
                    "[Delivery gate] ISRC differs between editions of the same album; same recording accepted"
                );
            } else {
                failures.push(format!(
                    "isrc mismatch: delivered item '{item_isrc}' vs catalog '{catalog}'"
                ));
            }
        }
    }
    // El ISRC del fichero, cuando el formato lo declara, no puede contradecir
    // al del ítem que lo generó.
    if let (Some(item), Some(file)) = (
        item_isrc.as_deref(),
        delivered.isrc.as_deref().and_then(normalized_isrc),
    ) {
        if item != file {
            failures.push(format!(
                "tag 'isrc' mismatch: file '{file}' vs delivered item '{item}'"
            ));
        }
    }

    let isrc_matches = match (&catalog_isrc, &item_isrc) {
        (Some(catalog), Some(item)) => catalog == item,
        _ => false,
    };

    // #796: con el ISRC acreditado, el título y el artista del catálogo dejan de
    // ser la identidad (la identidad la lleva el ISRC): un título al que el
    // fichero no añade la versión que el catálogo guarda aparte, y un artista
    // que es alias del crédito, no son un rechazo ni una revisión. Sin ISRC
    // acreditado ninguna de las dos concesiones se aplica.
    let mut title_mismatch = tag_mismatch(
        delivered.title.as_deref(),
        Some(expected.title.as_str()),
        "title",
        titles_match,
    );
    if title_mismatch.is_some() && isrc_matches {
        if let Some(file_title) = delivered
            .title
            .as_deref()
            .map(str::trim)
            .filter(|title| !title.is_empty())
        {
            if title_lacks_version_suffix(file_title, expected.title.trim()) {
                tracing::info!(
                    file_title,
                    catalog_title = expected.title.as_str(),
                    "[Delivery gate] same ISRC: the file title lacks the version suffix the catalog keeps; accepted"
                );
                title_mismatch = None;
            } else if same_title_ignoring_version_noise(file_title, expected.title.trim()) {
                // #871: remaster, «Mono LP Version», puntuación y espacios no
                // cambian la grabación que el ISRC ya acredita.
                tracing::info!(
                    file_title,
                    catalog_title = expected.title.as_str(),
                    "[Delivery gate] same ISRC: the titles differ only in version noise or punctuation; accepted"
                );
                title_mismatch = None;
            } else {
                // #861: con el mismo ISRC, la diferencia puede explicarla el
                // álbum de un lado, la escritura bilingüe o la numeración de
                // parte.
                let delivered_albums = [delivered.album.as_deref(), item_album_tag(item)];
                let catalog_albums = [expected.album.as_deref()];
                if title_difference_explained(
                    file_title,
                    expected.title.trim(),
                    &delivered_albums,
                    &catalog_albums,
                ) {
                    tracing::info!(
                        file_title,
                        catalog_title = expected.title.as_str(),
                        "[Delivery gate] same ISRC: the title difference is explained by the album, the script or the part numbering; accepted"
                    );
                    title_mismatch = None;
                }
            }
        }
    }
    let artist_mismatch = tag_mismatch(
        delivered.artist.as_deref(),
        Some(expected.artist.as_str()),
        "artist",
        artists_match,
    );
    let title_ok = title_mismatch.is_none();
    let catalog_album = expected
        .album
        .as_deref()
        .map(str::trim)
        .filter(|album| !album.is_empty());
    let item_album = item
        .and_then(|item| item.album.as_deref())
        .map(str::trim)
        .filter(|album| !album.is_empty());
    let different_release = match (catalog_album, item_album) {
        (Some(catalog), Some(item)) => !catalog.eq_ignore_ascii_case(item),
        _ => false,
    };
    // #831: el mismo álbum con otro sufijo de versión no es una recopilación
    // distinta del release del catálogo.
    let same_album_family = match (catalog_album, item_album) {
        (Some(catalog), Some(item)) => same_album(item, catalog),
        _ => false,
    };
    let identity_confirmed = isrc_matches && title_ok;

    if let Some(mismatch) = title_mismatch {
        if isrc_matches {
            review.push(format!(
                "same recording ISRC '{}' but the title needs manual review: {mismatch}",
                catalog_isrc.as_deref().unwrap_or("<unknown>")
            ));
        } else {
            failures.push(mismatch);
        }
    }
    if let Some(mismatch) = artist_mismatch {
        let artist_tag_present = delivered
            .artist
            .as_deref()
            .is_some_and(|artist| !artist.trim().is_empty());
        if isrc_matches && artist_tag_present {
            // #796: «The Supremes» vs «Diana Ross & The Supremes»: el proveedor
            // acredita la misma grabación (ISRC) con otro alias del artista.
            // Es una nota informativa, no un fallo. Un tag de artista ausente
            // sí sigue siendo un fallo: no es un alias, es un fichero sin tag.
            tracing::info!(
                note = mismatch.as_str(),
                "[Delivery gate] same ISRC: artist alias differs from the catalog credit; accepted"
            );
        } else {
            failures.push(mismatch);
        }
    }

    if identity_confirmed && different_release {
        // #664: el gate re-decide la edición con el release entregado. Una
        // recopilación en lugar del álbum del catálogo no se da por buena.
        if !same_album_family
            && item.is_some_and(|item| item.release_kind == ReleaseKind::Compilation)
        {
            review.push(format!(
                "edition: delivered compilation '{}' instead of catalog release '{}'",
                item_album.unwrap_or_default(),
                catalog_album.unwrap_or_default()
            ));
            return;
        }
        // ED-03: la posición y el álbum corroboran solo dentro del mismo
        // release. La grabación ya está acreditada por ISRC y título
        // calificado, y el release entregado es otro: no se exigen los del
        // catálogo.
        return;
    }

    if let Some(mismatch) = album_mismatch {
        failures.push(mismatch);
    }
    // #861: el mismo ISRC, el título acreditado y el mismo álbum (salvo sufijo
    // de versión) son la misma grabación en otra edición del álbum: el orden
    // de pistas puede diferir sin que sea otra entrega.
    let file_album = delivered
        .album
        .as_deref()
        .map(str::trim)
        .filter(|album| !album.is_empty());
    let same_album_same_recording = isrc_matches
        && title_ok
        && match (file_album, catalog_album) {
            (Some(file), Some(catalog)) => same_album(file, catalog),
            _ => false,
        };
    if let Some(expected_track) = expected.track_number {
        if delivered.track_number != Some(expected_track) && !same_album_same_recording {
            failures.push(format!(
                "track number mismatch: file {:?} vs catalog {}",
                delivered.track_number, expected_track
            ));
        }
    }
    if let Some(expected_disc) = expected.disc_number {
        if delivered.disc_number != Some(expected_disc) {
            failures.push(format!(
                "disc number mismatch: file {:?} vs catalog {}",
                delivered.disc_number, expected_disc
            ));
        }
    }
}

/// #831: clave de un título de álbum sin los sufijos de versión («Deluxe
/// Version», «Expanded Edition», «Remastered»…): lo que nombra el álbum.
fn album_key(value: &str) -> String {
    title_key(&strip_edition_qualifiers(value))
}

/// [`album_key`] que quita además los sufijos de empaquetado y de banda sonora.
/// Un «: » separa el sufijo igual que un guion («Film: Original Soundtrack»).
fn packaging_free_album_key(value: &str) -> String {
    let value = fold_key(value).replace(": ", " - ");
    spelled_out_key(&strip_qualifiers_with(&value, is_album_packaging))
}

/// Clave de álbum sin puntuación y con las abreviaturas de «soundtrack» escritas
/// enteras.
fn spelled_out_key(value: &str) -> String {
    album_key(&punctuation_free(value))
        .split(' ')
        .map(canonical_soundtrack_word)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Palabras que dicen cómo se empaqueta o dónde se vende un álbum. Fuera quedan
/// los números («Disc 2», «Vol. 2» nombran otro volumen) y los países que en un
/// título suelen decir el idioma («Japanese Version» es otra grabación).
const PACKAGING_WORDS: &[&str] = &[
    "double",
    "disc",
    "cd",
    "lp",
    "vinyl",
    "special",
    "limited",
    "standard",
    "regular",
    "super",
    "complete",
    "bonus",
    "track",
    "tracks",
    "collectors",
    "us",
    "usa",
    "uk",
    "eu",
    "american",
    "british",
    "european",
];

/// Lo que esas palabras califican: sin una de estas el grupo no es un sufijo de
/// empaquetado («Bonus Disc» es otro disco, no otra edición).
const PACKAGING_NOUNS: &[&str] = &["version", "edition", "release", "album"];

/// Nombres de la banda sonora de una obra.
const SOUNDTRACK_NOUNS: &[&str] = &["soundtrack", "ost"];

/// La obra a la que pertenece una banda sonora.
const SCREEN_WORDS: &[&str] = &[
    "motion",
    "picture",
    "film",
    "movie",
    "series",
    "show",
    "television",
    "tv",
];

/// Enlaces de un crédito de banda sonora («Music from and Inspired by the…»).
const SOUNDTRACK_CREDIT_WORDS: &[&str] = &["music", "songs", "from", "and", "inspired", "by"];

/// Palabras que nombran otro álbum de la misma obra, no su banda sonora.
const OTHER_WORK_ALBUM_WORDS: &[&str] = &[
    "score", "cast", "broadway", "stage", "season", "episode", "first", "second", "third",
];

/// ¿Es el texto un sufijo de álbum que no cambia qué álbum es? Un calificativo de
/// edición, un empaquetado («Double Disc Version», «U.S. Release», «The Album») o
/// el crédito de una banda sonora («Music from and Inspired by the … Film»).
///
/// Solo vale para álbumes, que nunca acreditan solos una grabación; el título de
/// la pista usa [`is_edition_qualifier`]. Toda palabra tiene que ser conocida:
/// «Live», «Vol. 2», «Original Score», «Broadway Cast» o «Mono Version» dejan el
/// sufijo como está.
/// La excepción es la marca de la obra («the Netflix Film»), hasta tres palabras
/// entre «the» y la obra.
fn is_album_packaging(text: &str) -> bool {
    if is_edition_qualifier(text) {
        return true;
    }
    let folded = fold_key(text);
    let words: Vec<String> = folded
        .split(' ')
        .map(|word| word.chars().filter(|c| c.is_alphanumeric()).collect())
        .filter(|word: &String| !word.is_empty() && !is_year_token(word))
        .map(|word| canonical_soundtrack_word(&word).to_string())
        .collect();
    let has = |list: &[&str]| words.iter().any(|word| list.contains(&word.as_str()));
    if has(&["mono", "stereo", "mix"]) {
        return false;
    }

    let is_soundtrack = has(SOUNDTRACK_NOUNS)
        || (matches!(words.first().map(String::as_str), Some("music" | "songs"))
            && words.get(1).is_some_and(|word| word == "from")
            && has(SCREEN_WORDS));
    let is_known = |word: &str| {
        is_edition_word(word)
            || PACKAGING_WORDS.contains(&word)
            || PACKAGING_NOUNS.contains(&word)
            || (is_soundtrack
                && (SOUNDTRACK_NOUNS.contains(&word)
                    || SCREEN_WORDS.contains(&word)
                    || SOUNDTRACK_CREDIT_WORDS.contains(&word)))
    };
    let unknown: Vec<usize> = (0..words.len()).filter(|i| !is_known(&words[*i])).collect();
    let only_names_the_brand = match (unknown.first(), unknown.last()) {
        (Some(&first), Some(&last)) => {
            is_soundtrack
                && last - first < 3
                && first > 0
                && words[first - 1] == "the"
                && words
                    .get(last + 1)
                    .is_some_and(|word| SCREEN_WORDS.contains(&word.as_str()))
                && words[first..=last].iter().all(|word| {
                    !RECORDING_DESCRIPTORS.contains(&word.as_str())
                        && !SECTION_PREFIX_WORDS.contains(&word.as_str())
                        && !OTHER_WORK_ALBUM_WORDS.contains(&word.as_str())
                        && !word.chars().any(|c| c.is_ascii_digit())
                })
        }
        _ => true,
    };
    only_names_the_brand && (is_soundtrack || has(PACKAGING_NOUNS))
}

/// Las abreviaturas de «soundtrack» que usan los catálogos.
fn canonical_soundtrack_word(word: &str) -> &str {
    match word {
        "sndtrk" | "sndtrck" | "soundtrk" => "soundtrack",
        other => other,
    }
}

/// #831: ¿nombran el mismo álbum una vez quitados los sufijos de versión?
fn same_album(delivered: &str, catalog: &str) -> bool {
    if delivered.eq_ignore_ascii_case(catalog) {
        return true;
    }
    let key = album_key(catalog);
    if !key.is_empty() && key == album_key(delivered) {
        return true;
    }
    // #871: «Album: The Story» y «Album - The Story» nombran el mismo álbum.
    let loose = spelled_out_key(catalog);
    if !loose.is_empty() && loose == spelled_out_key(delivered) {
        return true;
    }
    // «Celebration (Double Disc Version)», «Film (Original Sndtrk)».
    let bare = packaging_free_album_key(catalog);
    !bare.is_empty() && bare == packaging_free_album_key(delivered)
}

/// #831: el ISRC del ítem entregado y el del catálogo difieren, pero es la misma
/// grabación publicada en dos ediciones del mismo álbum: título, artista y álbum
/// coinciden (normalizados) y la duración, entregada o ya sin el silencio
/// recortado, cae a ±2 s de la del catálogo.
/// Sin tag de álbum, sin duración física o sin duración de catálogo no hay
/// evidencia suficiente: el ISRC distinto sigue siendo un rechazo. Un álbum
/// distinto o una duración fuera de tolerancia tampoco la dan.
fn same_recording_on_another_edition(
    delivered: &DeliveredTags,
    expected: &ExpectedDelivery,
    item: Option<&DeliveredItemEvidence>,
    duration: Option<DeliveredDuration>,
) -> bool {
    let (Some(file_title), Some(file_artist), Some(file_album), Some(catalog_album)) = (
        delivered.title.as_deref().map(str::trim),
        delivered.artist.as_deref().map(str::trim),
        delivered.album.as_deref().map(str::trim),
        expected.album.as_deref().map(str::trim),
    ) else {
        return false;
    };
    if file_title.is_empty()
        || file_artist.is_empty()
        || file_album.is_empty()
        || catalog_album.is_empty()
    {
        return false;
    }
    let item_album_agrees = item
        .and_then(|item| item.album.as_deref())
        .map(str::trim)
        .filter(|album| !album.is_empty())
        .is_none_or(|album| same_album(album, catalog_album));
    let (Some(duration), Some(catalog_ms)) = (duration, non_zero_catalog_duration(expected)) else {
        return false;
    };
    let duration_agrees = duration.matches_catalog(catalog_ms as f64 / 1000.0);
    // #871: la posición también es evidencia de que es la misma edición del
    // mismo álbum; con otra posición el ISRC distinto sigue siendo un rechazo.
    let track_agrees = match (expected.track_number, delivered.track_number) {
        (Some(catalog), Some(file)) => catalog == file,
        (Some(_), None) => false,
        (None, _) => true,
    };
    item_album_agrees
        && duration_agrees
        && track_agrees
        && same_album(file_album, catalog_album)
        && titles_match(file_title, expected.title.trim())
        && artists_match(file_artist, expected.artist.trim())
}

/// ISRC normalizado para comparar: sin guiones ni espacios y en mayúsculas.
/// `None` para un valor vacío (desconocido, no un ISRC).
fn normalized_isrc(value: &str) -> Option<String> {
    let normalized: String = value
        .chars()
        .filter(|c| *c != '-' && !c.is_whitespace())
        .flat_map(char::to_uppercase)
        .collect();
    (!normalized.is_empty()).then_some(normalized)
}

/// Compara un tag de texto con tolerancia de mayúsculas y espacios: el
/// contenido debe coincidir, el formato no. `matches` es el comparador del
/// campo: título, artista y álbum tienen reglas propias (#607). Devuelve el
/// incumplimiento para que el llamador decida entre rechazo y revisión.
fn tag_mismatch(
    delivered: Option<&str>,
    expected: Option<&str>,
    field: &str,
    matches: impl Fn(&str, &str) -> bool,
) -> Option<String> {
    let expected = expected?;
    let expected_norm = expected.trim();
    if expected_norm.is_empty() {
        return None;
    }
    let Some(delivered) = delivered.map(str::trim).filter(|t| !t.is_empty()) else {
        return Some(format!("tag '{field}' missing in the delivered file"));
    };
    if matches(delivered, expected_norm) {
        None
    } else {
        Some(format!(
            "tag '{field}' mismatch: file '{}' vs catalog '{}'",
            delivered, expected_norm
        ))
    }
}

/// Colapsa espacios y recorta: la identidad no debe depender del formato.
fn normalize_spacing(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Palabras que marcan un calificativo editorial de máster o de edición, no
/// parte del título de la obra (#607). «re-master» cubre «Re-mastered» sin el
/// guion de «remastered».
const EDITION_KEYWORDS: &[&str] = &[
    "remaster",
    "re-master",
    "anniversary",
    "deluxe",
    "expanded",
    "reissue",
    "re-issue",
];

fn is_year_token(word: &str) -> bool {
    let bytes = word.as_bytes();
    bytes.len() == 4 && bytes.iter().all(u8::is_ascii_digit)
}

/// #881: identidad de la toma que nombra un título. Los descriptores de otra
/// grabación se conservan normalizados y ordenados; el ruido de remaster no
/// aporta nada, así que «Song», «Song (2009 Remaster)» y «Song (Deluxe)»
/// comparten la toma de estudio (clave vacía). «Live at Wembley» y «Live»
/// comparten la toma «live»: el recinto no cambia la grabación.
pub(crate) fn recording_take_key(title: &str) -> String {
    let key = title_key(title);
    let mut takes: Vec<&str> = key
        .split_whitespace()
        .filter(|word| {
            RECORDING_DESCRIPTORS.contains(word)
                || matches!(
                    *word,
                    "edit" | "edited" | "rerecorded" | "re-recorded" | "re-record"
                )
        })
        .collect();
    takes.sort_unstable();
    takes.dedup();
    takes.join(" ")
}

/// Decide si el texto entre corchetes (o tras el último guion) es un
/// calificativo de edición: una palabra clave de máster, o un atributo de
/// mezcla de palabra entera («mono», «stereo», «mix», con año opcional).
/// Las variantes reales de grabación —«live», «remix», «radio edit», créditos
/// de mezcla largos («dj ponte ice pop mix»)— no son calificativos y no se
/// quitan: un «- Live» sigue siendo otra grabación que debe rechazarse.
///
/// #609: el calificativo se descarta solo si TODO él describe un cambio
/// editorial. Un grupo que mezcla un remaster con un descriptor de grabación
/// («(Live Remastered 2009)») identifica otra toma y se conserva entero.
fn is_edition_qualifier(text: &str) -> bool {
    let without_years = normalize_spacing(text)
        .to_ascii_lowercase()
        .split(' ')
        .filter(|word| !is_year_token(word))
        .collect::<Vec<_>>()
        .join(" ");
    let words: Vec<&str> = without_years
        .split(' ')
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|word| !word.is_empty())
        .collect();
    if words.is_empty() {
        return false;
    }
    if words
        .iter()
        .any(|word| RECORDING_DESCRIPTORS.contains(word))
    {
        return false;
    }
    if words.len() == 1 && matches!(words[0], "mono" | "stereo" | "mix") {
        return true;
    }
    // Una sola palabra desconocida («part 1», «dj ponte») impide quitar el
    // grupo: la evidencia de que todo él es editorial no está completa.
    words.iter().all(|word| is_edition_word(word))
        && words.iter().any(|word| {
            EDITION_KEYWORDS
                .iter()
                .any(|keyword| word.contains(keyword))
        })
}

/// Descriptores de otra grabación: si el calificativo los contiene, no es un
/// cambio editorial aunque nombre un remaster (#609).
const RECORDING_DESCRIPTORS: &[&str] = &[
    "live",
    "remix",
    "remixed",
    "acoustic",
    "demo",
    "instrumental",
];

/// Palabras neutras que acompañan a un calificativo editorial sin describir
/// una grabación distinta («(2009 Re-mastered Version)»).
const EDITION_FILLER_WORDS: &[&str] = &[
    "version",
    "edition",
    "the",
    "and",
    "digital",
    "digitally",
    "original",
];

/// Una palabra cuenta como editorial si es una clave de edición o una palabra
/// neutra; «mono», «stereo» y «mix» ya se aceptan solos.
fn is_edition_word(word: &str) -> bool {
    EDITION_KEYWORDS
        .iter()
        .any(|keyword| word.contains(keyword))
        || EDITION_FILLER_WORDS.contains(&word)
        || matches!(word, "mono" | "stereo" | "mix")
}

/// Quita los calificativos de edición de un título, en ambos apoyos que usa el
/// catálogo: grupos entre corchetes («(2009 Re-mastered Version)») y colas tras
/// guion (« - Remastered 2012», « - Mono», « - 2001 Mix»). Repite hasta punto
/// fijo porque un título puede traer más de un calificativo.
fn strip_edition_qualifiers(title: &str) -> String {
    strip_qualifiers_with(title, is_edition_qualifier)
}

/// [`strip_edition_qualifiers`] con el criterio de «calificativo» a elección.
fn strip_qualifiers_with(title: &str, is_qualifier: fn(&str) -> bool) -> String {
    let mut current = normalize_spacing(title);
    for _ in 0..4 {
        let next = strip_one_qualifier(&current, is_qualifier);
        if next == current {
            break;
        }
        current = next;
    }
    current
}

fn strip_one_qualifier(title: &str, is_qualifier: fn(&str) -> bool) -> String {
    let chars: Vec<char> = title.chars().collect();
    let mut kept = String::with_capacity(title.len());
    let mut i = 0;
    while i < chars.len() {
        let open = chars[i];
        if open == '(' || open == '[' {
            let close = if open == '(' { ')' } else { ']' };
            if let Some(end) = find_matching_bracket(&chars, i, open, close) {
                let inner: String = chars[i + 1..end].iter().collect();
                if is_qualifier(&inner) {
                    i = end + 1;
                    continue;
                }
            }
        }
        kept.push(chars[i]);
        i += 1;
    }
    let collapsed = normalize_spacing(&kept);
    for separator in [" - ", " – ", " — "] {
        if let Some(position) = collapsed.rfind(separator) {
            let tail = &collapsed[position + separator.len()..];
            if is_qualifier(tail) {
                return normalize_spacing(&collapsed[..position]);
            }
        }
    }
    collapsed
}

/// Posición del corchete que cierra el grupo que abre `open`, respetando el
/// anidamiento del mismo tipo. `None` si el grupo queda abierto.
fn find_matching_bracket(
    chars: &[char],
    open_index: usize,
    open: char,
    close: char,
) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, &ch) in chars[open_index..].iter().enumerate() {
        if ch == open {
            depth += 1;
        } else if ch == close {
            depth -= 1;
            if depth == 0 {
                return Some(open_index + offset);
            }
        }
    }
    None
}

/// Prefijo de rol tipo «Compositor: obra» (catálogo clásico, #607 q205): el
/// prefijo nombra a quien firmó la obra y el resto identifica la pieza.
/// Solo se acepta el prefijo completo y corto; nunca un «:» interno largo.
///
/// #609: un prefijo que numera una sección («Part 1», «Act II», «Vol. 2») no
/// es un rol. Se rechazan prefijos con dígitos o que empiezan por una palabra
/// de sección; «Chopin:» sigue valiendo.
fn without_role_prefix(value: &str) -> Option<&str> {
    let (prefix, rest) = value.split_once(':')?;
    let prefix = prefix.trim();
    let rest = rest.trim();
    if prefix.is_empty() || rest.is_empty() || prefix.chars().count() > 40 {
        return None;
    }
    if prefix.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    let first_word = prefix
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_ascii_lowercase();
    if SECTION_PREFIX_WORDS.contains(&first_word.as_str()) {
        return None;
    }
    Some(rest)
}

/// Palabras que numeran una sección de la obra, no un rol de compositor.
const SECTION_PREFIX_WORDS: &[&str] = &[
    "part", "act", "movement", "mvt", "vol", "volume", "disc", "disk", "side", "pt", "no",
    "chapter", "book", "scene", "track",
];

/// Alias documentados de títulos (pares simétricos, ya normalizados).
/// «★» es el título real de la pista de Bowie (2016); el catálogo puede
/// traer «Blackstar» (#607). Lista cerrada: ampliarla exige evidencia de
/// identidad, no abre la puerta a cualquier «título alternativo».
const KNOWN_TITLE_ALIASES: &[(&str, &str)] = &[("★", "blackstar")];

/// #607: comparación de títulos entre fichero y catálogo. El proveedor y la
/// biblioteca discrepan en calificativos editoriales («1979» vs «1979 -
/// Remastered 2012» y a la inversa), en prefijos de rol («Chopin: …») y en
/// alias documentados («★» vs «Blackstar»). Un título totalmente distinto, o
/// una variante real de grabación («- Live», «(Remix)»), sigue sin coincidir.
fn titles_match(delivered: &str, catalog: &str) -> bool {
    let delivered = strip_edition_qualifiers(&fold_typography(delivered));
    let catalog = strip_edition_qualifiers(&fold_typography(catalog));
    if delivered.eq_ignore_ascii_case(&catalog) {
        return true;
    }
    // #796: «LOYAL [Remix]» vs «LOYAL - Remix»: las mismas palabras con otro
    // apoyo (corchetes, paréntesis o guion), mayúsculas o diacríticos.
    if title_key(&delivered) == title_key(&catalog) {
        return true;
    }
    let alias_hit = KNOWN_TITLE_ALIASES.iter().any(|(a, b)| {
        (delivered.eq_ignore_ascii_case(a) && catalog.eq_ignore_ascii_case(b))
            || (delivered.eq_ignore_ascii_case(b) && catalog.eq_ignore_ascii_case(a))
    });
    if alias_hit {
        return true;
    }
    if let Some(rest) = without_role_prefix(&catalog) {
        if rest.eq_ignore_ascii_case(&delivered) {
            return true;
        }
    }
    if let Some(rest) = without_role_prefix(&delivered) {
        if rest.eq_ignore_ascii_case(&catalog) {
            return true;
        }
    }
    false
}

/// Letra sin diacrítico para la clave de comparación. Cubre Latin-1 y Latin
/// Extended-A, que es lo que traen los catálogos de música occidental; un
/// carácter fuera de la tabla se conserva tal cual (cirílico, CJK…).
fn push_folded(c: char, out: &mut String) {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => out.push('a'),
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => out.push('c'),
        'ď' | 'đ' => out.push('d'),
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => out.push('e'),
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => out.push('g'),
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => out.push('i'),
        'ĺ' | 'ļ' | 'ľ' | 'ł' => out.push('l'),
        'ñ' | 'ń' | 'ņ' | 'ň' => out.push('n'),
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => out.push('o'),
        'ŕ' | 'ŗ' | 'ř' => out.push('r'),
        'ś' | 'ŝ' | 'ş' | 'š' => out.push('s'),
        'ţ' | 'ť' | 'ŧ' => out.push('t'),
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => out.push('u'),
        'ý' | 'ÿ' | 'ŷ' => out.push('y'),
        'ź' | 'ż' | 'ž' => out.push('z'),
        'ß' => out.push_str("ss"),
        'æ' => out.push_str("ae"),
        'œ' => out.push_str("oe"),
        // Marcas combinantes de un texto ya descompuesto (NFD).
        '\u{0300}'..='\u{036F}' => {}
        other => out.push(other),
    }
}

/// Lleva las variantes tipográficas de un mismo signo a su forma ASCII: cada
/// servicio escribe el apóstrofo, las comillas, los guiones o la elipsis a su
/// manera. La raya («—») separa siempre, con o sin espacios alrededor. Los
/// espacios Unicode ya los colapsa [`normalize_spacing`]; aquí caen los
/// caracteres de ancho cero, que no lo son.
fn fold_typography(value: &str) -> String {
    let mut folded = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' | '\u{2032}' | '\u{02B9}'
            | '\u{02BB}' | '\u{02BC}' | '\u{2039}' | '\u{203A}' | '\u{00B4}' | '\u{FF07}' | '`' => {
                folded.push('\'')
            }
            '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' | '\u{2033}' | '\u{00AB}'
            | '\u{00BB}' | '\u{FF02}' => folded.push('"'),
            '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2212}' | '\u{FE63}'
            | '\u{FF0D}' => folded.push('-'),
            '\u{2014}' | '\u{2015}' => folded.push_str(" - "),
            '\u{2026}' => folded.push_str("..."),
            '\u{00AD}' | '\u{200B}'..='\u{200F}' | '\u{2060}' | '\u{FEFF}' => {}
            other => folded.push(other),
        }
    }
    folded
}

/// Clave de comparación de un texto de identidad: minúsculas, sin diacríticos
/// y con los espacios colapsados. Nunca se muestra ni se persiste; solo decide
/// si dos grafías son el mismo texto (#796).
fn fold_key(value: &str) -> String {
    let mut folded = String::with_capacity(value.len());
    for c in fold_typography(value).to_lowercase().chars() {
        push_folded(c, &mut folded);
    }
    normalize_spacing(&folded)
}

/// #796: clave de un título que ignora el apoyo de la versión: corchetes,
/// paréntesis y guiones de separación valen lo mismo, de modo que «LOYAL
/// [Remix]» y «LOYAL - Remix» (o «(Live / Unplugged)» y «- Live / Unplugged»)
/// son el mismo título. Un guion dentro de una palabra («Re-master») se
/// conserva: solo se descarta el que está suelto entre espacios.
fn title_key(value: &str) -> String {
    let spaced: String = fold_key(value)
        .chars()
        .map(|c| match c {
            '(' | ')' | '[' | ']' | '{' | '}' => ' ',
            other => other,
        })
        .collect();
    spaced
        .split_whitespace()
        .filter(|word| *word != "-")
        .collect::<Vec<_>>()
        .join(" ")
}

/// #796: el título del fichero es el del catálogo sin su sufijo de versión. Qobuz
/// y Tidal guardan la versión («Acoustic», «Single Version», «Fred Falke
/// Remix») en un campo aparte; la etiqueta del fichero lleva solo el título
/// base, mientras que el catálogo lo trae compuesto («Sorry - Acoustic»).
///
/// Solo es evidencia de identidad junto a un ISRC coincidente: el llamador
/// decide. Aquí «prefijo» exige que el resto sea un sufijo de versión que abre
/// tras « - » o antes de «(» / «[»: «Sorry» no es prefijo de «Sorrybody». La
/// excepción es el sufijo en directo («- Live at Oslo»): nombra otro evento de
/// grabación y contradice un ISRC de estudio, así que sigue yendo a revisión
/// manual (#627/ED-04).
fn title_lacks_version_suffix(delivered: &str, catalog: &str) -> bool {
    let Some(version) = version_suffix(catalog, delivered) else {
        return false;
    };
    !version
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| word == "live")
}

/// El texto de versión (plegado) que `longer` añade a `shorter`: `shorter` es
/// un prefijo de palabra de `longer` y el resto abre tras « - » o dentro de
/// «(» / «[». `None` si no es ese caso. Lo comparten el aval del ISRC (#796) y
/// la explicación por álbum (#861).
fn version_suffix(longer: &str, shorter: &str) -> Option<String> {
    let shorter = fold_key(&strip_edition_qualifiers(shorter));
    let longer = fold_key(&strip_edition_qualifiers(longer));
    if shorter.is_empty() {
        return None;
    }
    let rest = longer.strip_prefix(shorter.as_str())?;
    let version = rest.trim_start();
    let detached =
        rest.starts_with(char::is_whitespace) || rest.starts_with('(') || rest.starts_with('[');
    let opens_version =
        version.starts_with('(') || version.starts_with('[') || version.starts_with("- ");
    if !detached || !opens_version || !version.chars().any(char::is_alphanumeric) {
        return None;
    }
    Some(version.to_string())
}

/// Palabras que, dentro de un grupo de versión, no describen otra toma sino el
/// máster o la edición (#871): «2008 Remastered Original Mono LP Version».
const VERSION_NOISE_WORDS: &[&str] = &[
    "remaster",
    "remastered",
    "re-master",
    "re-mastered",
    "version",
    "edition",
    "mono",
    "stereo",
    "lp",
    "album",
    "deluxe",
    "expanded",
    "reissue",
    "re-issue",
    "anniversary",
    "the",
    "and",
    "original",
    "digital",
    "digitally",
];

/// Palabras de [`VERSION_NOISE_WORDS`] que solas no bastan para llamar «ruido»
/// a un grupo: «(The Original)» no es un calificativo de máster.
const VERSION_NOISE_CONNECTORS: &[&str] = &["the", "and", "original", "digital", "digitally"];

/// #871: ¿es todo el grupo ruido de máster o de versión? Los años se ignoran;
/// «Live», «Remix», «Acoustic», «Demo», «Instrumental» o cualquier palabra que
/// no sea de máster («Edit», «Rerecorded»…) lo descartan: esas son otra toma.
fn is_version_noise_group(text: &str) -> bool {
    let lowered = normalize_spacing(text).to_lowercase();
    let words: Vec<&str> = lowered
        .split(' ')
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|word| !word.is_empty() && !is_year_token(word))
        .collect();
    if words.is_empty()
        || words
            .iter()
            .any(|word| RECORDING_DESCRIPTORS.contains(word))
    {
        return false;
    }
    words.iter().all(|word| VERSION_NOISE_WORDS.contains(word))
        && words
            .iter()
            .any(|word| !VERSION_NOISE_CONNECTORS.contains(word))
}

/// #871: texto plegado en el que los apóstrofos desaparecen y el resto de la
/// puntuación pasa a espacio, salvo guiones y corchetes, que delimitan el
/// calificativo de versión. «Wot's...Uh» → «wots uh».
fn punctuation_free(value: &str) -> String {
    let spaced: String = fold_key(value)
        .chars()
        .filter(|c| *c != '\'')
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '(' | ')' | '[' | ']') {
                c
            } else {
                ' '
            }
        })
        .collect();
    normalize_spacing(&spaced)
}

/// Título sin ruido de versión ni puntuación, para comparar con el ISRC ya
/// acreditado (#871).
fn version_noise_key(title: &str) -> String {
    title_key(&strip_qualifiers_with(
        &punctuation_free(title),
        is_version_noise_group,
    ))
}

/// #871: con el mismo ISRC, dos títulos que solo difieren en sufijos de máster o
/// de versión, en la puntuación o en los espacios son la misma grabación. Una
/// toma distinta (Live, Remix, Acoustic, Demo, Edit, Rerecorded…) deja claves
/// distintas y sigue yendo a revisión.
fn same_title_ignoring_version_noise(file_title: &str, catalog_title: &str) -> bool {
    let file = version_noise_key(file_title);
    !file.is_empty() && file == version_noise_key(catalog_title)
}

/// Álbum del ítem entregado, si lo trae.
fn item_album_tag(item: Option<&DeliveredItemEvidence>) -> Option<&str> {
    item.and_then(|item| item.album.as_deref())
}

/// #861: con el ISRC acreditado, ¿se explica la diferencia de título sin
/// contradecir la grabación? Tres vías, todas simétricas entre fichero y
/// catálogo:
/// - el sufijo de versión de un lado nombra el álbum del OTRO lado («Canción -
///   Live At X/1991» frente a «Canción» en el álbum «Live At X»); el álbum del
///   propio lado no vale, porque «Canción (Live)» en «Álbum (Live)» frente a
///   la de estudio sigue siendo otra grabación;
/// - un lado trae además palabras de otra escritura (hangul + latino frente a
///   latino);
/// - solo cambia la numeración de parte («Pt 1», «Part 1»).
fn title_difference_explained(
    file_title: &str,
    catalog_title: &str,
    delivered_albums: &[Option<&str>],
    catalog_albums: &[Option<&str>],
) -> bool {
    if let Some(suffix) = version_suffix(catalog_title, file_title) {
        if suffix_named_by_albums(&suffix, delivered_albums) {
            return true;
        }
    }
    if let Some(suffix) = version_suffix(file_title, catalog_title) {
        if suffix_named_by_albums(&suffix, catalog_albums) {
            return true;
        }
    }
    let file_latin = latin_script_key(file_title);
    let catalog_latin = latin_script_key(catalog_title);
    if !file_latin.is_empty()
        && file_latin == catalog_latin
        && (file_latin != title_key(file_title) || catalog_latin != title_key(catalog_title))
    {
        return true;
    }
    let file_base = without_part_number(&file_latin);
    let catalog_base = without_part_number(&catalog_latin);
    !file_base.is_empty() && file_base == catalog_base
}

fn is_non_latin_letter(c: char) -> bool {
    // Latin, Latin-1, Latin Extended A/B y Latin Extended Additional.
    c.is_alphabetic() && c as u32 > 0x024F && !(0x1E00..=0x1EFF).contains(&(c as u32))
}

/// Clave de título sin las palabras de otra escritura (hangul, cirílico…).
fn latin_script_key(value: &str) -> String {
    let key = title_key(value);
    key.split_whitespace()
        .filter(|word| !word.chars().any(is_non_latin_letter))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Quita una numeración de parte final («pt 1», «pt. 2», «part iii») de una
/// clave de título.
fn without_part_number(key: &str) -> String {
    let words: Vec<&str> = key.split_whitespace().collect();
    if let [head @ .., marker, number] = words.as_slice() {
        const ROMAN: &[&str] = &["i", "ii", "iii", "iv", "v", "vi", "vii", "viii", "ix", "x"];
        let is_number = number.chars().all(|c| c.is_ascii_digit()) || ROMAN.contains(number);
        if is_number && matches!(*marker, "pt" | "pt." | "part") {
            return head.join(" ");
        }
    }
    words.join(" ")
}

/// ¿Las palabras del sufijo (sin años) son una secuencia contigua del título de
/// alguno de los álbumes? Un sufijo sin palabras propias, o ausente de los
/// álbumes, no está explicado.
fn suffix_named_by_albums(suffix: &str, albums: &[Option<&str>]) -> bool {
    let tokens = |value: &str| -> Vec<String> {
        fold_key(value)
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_string)
            .collect()
    };
    let suffix_tokens: Vec<String> = tokens(suffix)
        .into_iter()
        .filter(|word| !is_year_token(word))
        .collect();
    if suffix_tokens.is_empty() {
        return false;
    }
    albums.iter().flatten().any(|album| {
        let album_tokens = tokens(album);
        album_tokens
            .windows(suffix_tokens.len())
            .any(|window| window == suffix_tokens.as_slice())
    })
}

/// Un nombre de artista comparable: plegado y sin puntuación final («Albert
/// Hammond Jr.» y «Albert Hammond Jr»). Si recortar deja el nombre vacío
/// («?») se conserva entero.
fn artist_key(value: &str) -> String {
    let folded = fold_key(value);
    let trimmed = folded
        .trim_end_matches(|c: char| c.is_ascii_punctuation() || c.is_whitespace())
        .to_string();
    if trimmed.is_empty() {
        folded
    } else {
        trimmed
    }
}

/// Los artistas distintos de un crédito, ya plegados. Separadores de crédito:
/// «,», «;», « & », « x », « feat. », « ft. », « featuring ». Se compara como
/// conjunto: el orden y las repeticiones («Albert Hammond Jr, Albert Hammond
/// Jr.») no cambian a quién se acredita.
fn credit_artists(credit: &str) -> std::collections::BTreeSet<String> {
    let separated = fold_key(credit)
        .replace(';', ",")
        .replace(" & ", ",")
        .replace(" x ", ",")
        .replace(" feat. ", ",")
        .replace(" feat ", ",")
        .replace(" ft. ", ",")
        .replace(" featuring ", ",");
    separated
        .split(',')
        .map(artist_key)
        .filter(|artist| !artist.is_empty())
        .collect()
}

/// `name` es el elemento inicial de `credit` (ambos plegados): lo sigue una
/// coma y más créditos. La puntuación que `name` perdió al plegarse («Jr.»)
/// puede quedar entre el nombre y la coma.
fn leads_credit(credit: &str, name: &str) -> bool {
    credit.strip_prefix(name).is_some_and(|rest| {
        rest.trim_start_matches(|c: char| c.is_ascii_punctuation() && c != ',')
            .strip_prefix(',')
            .is_some_and(|others| !others.trim().is_empty())
    })
}

/// #607: comparación de artistas. El crédito del catálogo («A, B, C») es una
/// lista separada por «, » de artistas o de variantes del mismo nombre; el
/// escritor de etiquetas toma el primero. Se acepta la igualdad completa o que
/// el artista del fichero sea el elemento inicial del crédito. Un nombre con
/// coma («Tyler, The Creator», «The Good, The Bad and The Queen») sobrevive
/// porque se compara contra el crédito entero, nunca contra fragmentos
/// separados por coma: «The Bad and The Queen» no es «The Good, The Bad and
/// The Queen» y un «feat.» aislado no acredita al artista principal.
///
/// #796: la comparación ignora mayúsculas, diacríticos y puntuación final, y
/// dos créditos con el mismo conjunto de artistas coinciden aunque cambien el
/// orden, el separador o las repeticiones. Que el artista del fichero sea solo
/// uno de varios del catálogo («Reza Safinia» vs «Nothing But Thieves, Reza
/// Safinia») NO basta sin evidencia de la grabación: lo admite el ISRC
/// coincidente en `verify_tags`, no este comparador.
fn artists_match(delivered: &str, catalog: &str) -> bool {
    let delivered_key = artist_key(delivered);
    let catalog_key = fold_key(catalog);
    if delivered_key.is_empty() || catalog_key.is_empty() {
        return false;
    }
    if delivered_key == artist_key(catalog) {
        return true;
    }
    if leads_credit(&catalog_key, &delivered_key) {
        return true;
    }
    let delivered_set = credit_artists(delivered);
    !delivered_set.is_empty() && delivered_set == credit_artists(catalog)
}

/// Relee los tags del fichero entregado distinguiendo lector ausente de
/// lectura fallida (#338). `NoReader` es falta de evidencia; `Unreadable` es
/// un fichero de un formato con lector que no se deja parsear, y el gate lo
/// trata como fallo.
///
/// D16: MP3 pasa a tener lector (ID3v2). Un MP3 sin tag es `Readable` con
/// campos ausentes —no `NoReader`—, para que el gate exija los tags que el
/// catálogo declara en vez de saltárselos.
pub fn read_delivered_tags(path: &Path) -> TagReadOutcome {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();

    if ext == "flac" || looks_like_flac(path) {
        return match read_flac_tags(path) {
            Ok(tags) => TagReadOutcome::Readable(tags),
            Err(reason) => TagReadOutcome::Unreadable(reason),
        };
    }
    if ext == "m4a" || ext == "aac" || ext == "mp4" {
        return match read_mp4_tags(path) {
            Ok(tags) => TagReadOutcome::Readable(tags),
            Err(reason) => TagReadOutcome::Unreadable(reason),
        };
    }
    if ext == "mp3" || crate::download::id3_writer::is_mp3_file(path) {
        return match read_mp3_tags(path) {
            Ok(tags) => TagReadOutcome::Readable(tags),
            Err(reason) => TagReadOutcome::Unreadable(reason),
        };
    }
    TagReadOutcome::NoReader
}

fn looks_like_flac(path: &Path) -> bool {
    read_prefix(path, 4).is_some_and(|bytes| AudioByteValidator::is_flac_magic(&bytes))
}

fn read_prefix(path: &Path, max_bytes: usize) -> Option<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let mut buffer = Vec::new();
    file.take(max_bytes as u64).read_to_end(&mut buffer).ok()?;
    Some(buffer)
}

fn vorbis_first(vorbis: &metaflac::block::VorbisComment, key: &str) -> Option<String> {
    vorbis
        .get(key)
        .and_then(|values| values.first())
        .map(|v| v.trim().to_string())
}

/// "3" o "3/12" → 3. Solo el número principal interesa al gate.
fn parse_number_prefix(raw: &str) -> Option<i64> {
    let digits: String = raw.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<i64>().ok()
}

fn read_flac_tag(path: &Path) -> Result<metaflac::Tag, String> {
    // metaflac puede hacer panic con una cadena de metadata cortada. El gate
    // debe fallar cerrado, no derribar el proceso; la lectura sigue siendo una.
    std::panic::catch_unwind(|| metaflac::Tag::read_from_path(path))
        .map_err(|_| format!("metaflac panicked while parsing '{}'", path.display()))?
        .map_err(|e| format!("metaflac cannot parse '{}': {e}", path.display()))
}

fn read_flac_tags(path: &Path) -> Result<DeliveredTags, String> {
    let tag = read_flac_tag(path)?;
    Ok(delivered_tags_from_flac_tag(&tag))
}

fn delivered_tags_from_flac_tag(tag: &metaflac::Tag) -> DeliveredTags {
    let vorbis = tag.vorbis_comments();
    let cover = tag
        .pictures()
        .find(|pic| pic.picture_type == metaflac::block::PictureType::CoverFront)
        .map(is_valid_flac_cover)
        .unwrap_or(false);
    DeliveredTags {
        title: vorbis.and_then(|v| vorbis_first(v, "TITLE")),
        artist: vorbis.and_then(|v| vorbis_first(v, "ARTIST")),
        album: vorbis.and_then(|v| vorbis_first(v, "ALBUM")),
        track_number: vorbis
            .and_then(|v| vorbis_first(v, "TRACKNUMBER"))
            .and_then(|raw| parse_number_prefix(&raw)),
        disc_number: vorbis
            .and_then(|v| vorbis_first(v, "DISCNUMBER"))
            .and_then(|raw| parse_number_prefix(&raw)),
        isrc: vorbis.and_then(|v| vorbis_first(v, "ISRC")),
        has_valid_cover: cover,
    }
}

fn read_mp4_tags(path: &Path) -> Result<DeliveredTags, String> {
    let tag = mp4ameta::Tag::read_from_path(path)
        .map_err(|e| format!("mp4ameta cannot parse '{}': {e}", path.display()))?;
    Ok(delivered_tags_from_mp4_tag(&tag))
}

fn delivered_tags_from_mp4_tag(tag: &mp4ameta::Tag) -> DeliveredTags {
    let cover = tag
        .artwork()
        .map(|img| is_valid_image_payload(img.data))
        .unwrap_or(false);
    DeliveredTags {
        title: tag.title().map(|v| v.trim().to_string()),
        artist: tag.artist().map(|v| v.trim().to_string()),
        album: tag.album().map(|v| v.trim().to_string()),
        track_number: tag.track_number().map(|v| v as i64),
        disc_number: tag.disc_number().map(|v| v as i64),
        isrc: tag.isrc().map(|v| v.trim().to_string()),
        has_valid_cover: cover,
    }
}

/// D16: lee el ID3v2 de un MP3 entregado. `id3_writer::read_mp3_tags` distingue
/// «sin tag» (`Ok` vacío) de «tag ilegible» (`Err`): aquí el segundo es
/// `Unreadable` y falla cerrado, como FLAC/M4A.
fn read_mp3_tags(path: &Path) -> Result<DeliveredTags, String> {
    let tags = crate::download::id3_writer::read_mp3_tags(path)
        .map_err(|e| format!("id3 cannot parse '{}': {e}", path.display()))?;
    Ok(DeliveredTags {
        title: tags.title,
        artist: tags.artist,
        album: tags.album,
        track_number: tags.track_number.map(i64::from),
        disc_number: tags.disc_number.map(i64::from),
        isrc: tags.isrc,
        has_valid_cover: tags
            .cover
            .as_ref()
            .is_some_and(|cover| is_valid_image_payload(&cover.data)),
    })
}

/// Una portada válida son bytes presentes que empiezan por la magia JPEG o
/// PNG. Un payload vacío, un placeholder o un formato ajeno no pasan.
fn is_valid_image_payload(data: &[u8]) -> bool {
    if data.len() < 8 {
        return false;
    }
    data.starts_with(&[0xFF, 0xD8, 0xFF]) // JPEG
        || data.starts_with(&[0x89, b'P', b'N', b'G']) // PNG
}

/// #623: FLAC additionally accepts a valid animated WebP CoverFront within 8 MB
/// with real canvas dimensions. M4A/MP3 keep the JPEG/PNG-only contract.
fn is_valid_flac_cover(pic: &metaflac::block::Picture) -> bool {
    if is_valid_image_payload(&pic.data) {
        return true;
    }
    // The block header can carry 0x0 on legacy taggers; the payload's real
    // canvas is the source of truth for "real dimensions > 0".
    pic.mime_type.eq_ignore_ascii_case("image/webp")
        && pic.data.len() <= MAX_EMBEDDED_ANIMATED_WEBP_BYTES
        && WebpByteValidator::validate_animated_webp(&pic.data)
            .map(|info| info.is_animated && info.canvas_width > 0 && info.canvas_height > 0)
            .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// FLAC sintético con STREAMINFO 16-bit/44.1kHz y total_samples que fija
    /// la duración (patrón de provider_gateway_test).
    fn write_flac_with_duration(path: &Path, total_samples: u64) {
        let mut flac_bytes = Vec::new();
        flac_bytes.extend_from_slice(b"fLaC");
        flac_bytes.extend_from_slice(&[0x80, 0x00, 0x00, 0x22]);
        let mut streaminfo = [0u8; 34];
        let block_size = (total_samples.min(65535)) as u16;
        streaminfo[0..2].copy_from_slice(&block_size.to_be_bytes());
        streaminfo[2..4].copy_from_slice(&block_size.to_be_bytes());
        // sample_rate (20 bits) = 44100, channels-1 (3 bits) = 1, bps-1 (5 bits) = 15
        streaminfo[10] = 0x0A;
        streaminfo[11] = 0xC4;
        streaminfo[12] = 0x42;
        streaminfo[13] = 0xF0;
        // total_samples: 36 bits, el byte 13 bajo el nibble 0xF0 aportado ya
        // vale 0, así que los 32 bits bajos van en los bytes 14-17.
        streaminfo[14..18]
            .copy_from_slice(&(u32::try_from(total_samples).unwrap_or(u32::MAX)).to_be_bytes());
        flac_bytes.extend_from_slice(&streaminfo);
        flac_bytes.extend_from_slice(&[0xFF, 0xF8, 0x18, 0x00, 0x00, 0x00, 0x00, 0x00]);
        std::fs::write(path, &flac_bytes).unwrap();
    }

    fn expected(duration_ms: i64) -> ExpectedDelivery {
        ExpectedDelivery {
            title: "Verified Track".to_string(),
            artist: "Verified Artist".to_string(),
            album: Some("Verified Album".to_string()),
            track_number: Some(3),
            disc_number: Some(1),
            isrc: None,
            catalog_duration_ms: Some(duration_ms),
        }
    }

    /// Expectativa vacía de identidad: solo compara duración (los tags vacíos
    /// del catálogo no exigen nada).
    fn duration_only(duration_ms: i64) -> ExpectedDelivery {
        ExpectedDelivery {
            catalog_duration_ms: Some(duration_ms),
            ..ExpectedDelivery::default()
        }
    }

    #[test]
    fn file_missing_or_empty_fails_closed() {
        let dir = tempfile::TempDir::new().unwrap();
        let missing = dir.path().join("missing.flac");
        let failures = verify_delivery(&missing, &expected(0), false, 0.0).unwrap_err();
        assert!(failures[0].contains("missing, not a regular file, or empty"));

        let empty = dir.path().join("empty.flac");
        std::fs::write(&empty, b"").unwrap();
        let failures = verify_delivery(&empty, &expected(0), false, 0.0).unwrap_err();
        assert!(failures[0].contains("missing, not a regular file, or empty"));
    }

    #[test]
    fn duration_within_tolerance_passes_and_beyond_fails() {
        let dir = tempfile::TempDir::new().unwrap();
        // Catálogo 200 s; físico 200.5 s → dentro de ±2 s.
        let path = dir.path().join("ok.flac");
        write_flac_with_duration(&path, 200 * 44_100 + 22_050);
        verify_delivery(&path, &duration_only(200_000), false, 0.0).expect("dentro de tolerancia");

        // Físico 197 s vs catálogo 200 s → fuera de la tolerancia fijada.
        let path = dir.path().join("truncated.flac");
        write_flac_with_duration(&path, 197 * 44_100);
        let failures = verify_delivery(&path, &duration_only(200_000), false, 0.0).unwrap_err();
        assert!(
            failures
                .iter()
                .any(|f| f.contains("duration out of tolerance")),
            "fallo de duración esperado, obtuve: {failures:?}"
        );

        // El trimmer de silencio amplía la tolerancia lo que recortó: el
        // mismo fichero truncado pasa con la tolerancia del trim legítimo.
        verify_delivery(&path, &duration_only(200_000), false, 3.0)
            .expect("3 s de trim legítimo no deben fallar la duración");
    }

    #[test]
    fn catalog_duration_zero_or_unknown_is_not_compared() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("short.flac");
        write_flac_with_duration(&path, 10 * 44_100);
        verify_delivery(&path, &duration_only(0), false, 0.0).expect("catálogo 0 = desconocido");
        let no_catalog = ExpectedDelivery {
            catalog_duration_ms: None,
            ..duration_only(0)
        };
        verify_delivery(&path, &no_catalog, false, 0.0).expect("catálogo ausente no se compara");
    }

    #[test]
    fn flac_tags_and_cover_are_corroborated() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("tagged.flac");
        write_flac_with_duration(&path, 200 * 44_100);

        // Sin tags: el gate falla por título, artista y álbum (el catálogo los
        // declara) y por portada cuando se pidió incrustarla.
        let failures = verify_delivery(&path, &expected(200_000), true, 0.0).unwrap_err();
        assert!(failures.iter().any(|f| f.contains("tag 'title' missing")));
        assert!(failures.iter().any(|f| f.contains("tag 'artist' missing")));
        assert!(failures.iter().any(|f| f.contains("tag 'album' missing")));
        assert!(failures.iter().any(|f| f.contains("cover art missing")));

        // Con tags correctos y sin pedir portada: pasa.
        let mut tag = metaflac::Tag::default();
        let vc = tag.vorbis_comments_mut();
        vc.set("TITLE", vec!["Verified Track"]);
        vc.set("ARTIST", vec!["Verified Artist"]);
        vc.set("ALBUM", vec!["Verified Album"]);
        vc.set("TRACKNUMBER", vec!["3"]);
        vc.set("DISCNUMBER", vec!["1"]);
        tag.write_to_path(&path).unwrap();
        verify_delivery(&path, &expected(200_000), false, 0.0)
            .expect("tags correctos y portada no exigida");
    }

    #[test]
    fn snapshot_obtiene_tags_y_metricas_con_una_lectura() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("snapshot.flac");
        write_flac_with_duration(&path, 200 * 44_100);
        let mut tag = metaflac::Tag::read_from_path(&path).unwrap();
        let vc = tag.vorbis_comments_mut();
        vc.set("TITLE", vec!["Verified Track"]);
        vc.set("ARTIST", vec!["Verified Artist"]);
        vc.set("ALBUM", vec!["Verified Album"]);
        vc.set("TRACKNUMBER", vec!["3"]);
        vc.set("DISCNUMBER", vec!["1"]);
        tag.write_to_path(&path).unwrap();

        let verified =
            verify_delivery_snapshot(&path, &expected(200_000), None, false, 0.0, None).unwrap();
        assert_eq!(verified.parser_reads, 1, "un parser para tags y STREAMINFO");
        assert_eq!(verified.delivered.title.as_deref(), Some("Verified Track"));
        let physical = verified.physical.clone().expect("métricas físicas");
        assert_eq!((physical.bit_depth, physical.sample_rate), (16, 44_100));
        assert_eq!(physical.duration_secs, Some(200.0));

        let reused =
            verify_delivery_snapshot(&path, &expected(200_000), None, false, 0.0, Some(physical))
                .unwrap();
        assert_eq!(reused.parser_reads, 1, "solo queda la lectura de tags");
        assert_eq!(reused.delivered, verified.delivered);
        assert_eq!(reused.physical, verified.physical);
    }

    #[test]
    fn flac_cover_validity_requires_image_magic() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("cover.flac");
        write_flac_with_duration(&path, 200 * 44_100);
        let mut tag = metaflac::Tag::default();
        let vc = tag.vorbis_comments_mut();
        vc.set("TITLE", vec!["Verified Track"]);
        vc.set("ARTIST", vec!["Verified Artist"]);
        vc.set("ALBUM", vec!["Verified Album"]);
        tag.write_to_path(&path).unwrap();

        // Payload de portada vacío o sin magia no es una portada válida.
        for (name, payload) in [
            ("empty", Vec::new()),
            ("not-image", b"GIF89a-not-an-image".to_vec()),
        ] {
            let mut tag = metaflac::Tag::read_from_path(&path).unwrap();
            tag.remove_picture_type(metaflac::block::PictureType::CoverFront);
            tag.add_picture(
                "image/jpeg",
                metaflac::block::PictureType::CoverFront,
                payload,
            );
            tag.write_to_path(&path).unwrap();
            let TagReadOutcome::Readable(delivered) = read_delivered_tags(&path) else {
                panic!("el FLAC de prueba debe ser legible");
            };
            assert!(
                !delivered.has_valid_cover,
                "portada {name} no debe contar como válida"
            );
            let failures = verify_delivery(&path, &expected(200_000), true, 0.0).unwrap_err();
            assert!(failures.iter().any(|f| f.contains("cover art missing")));
        }

        // Una portada PNG real pasa el gate completo (con los tags correctos).
        let png = vec![
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R',
        ];
        let mut tag = metaflac::Tag::read_from_path(&path).unwrap();
        tag.remove_picture_type(metaflac::block::PictureType::CoverFront);
        tag.add_picture("image/png", metaflac::block::PictureType::CoverFront, png);
        tag.write_to_path(&path).unwrap();
        let mut tag = metaflac::Tag::read_from_path(&path).unwrap();
        let vc = tag.vorbis_comments_mut();
        vc.set("TITLE", vec!["Verified Track"]);
        vc.set("ARTIST", vec!["Verified Artist"]);
        vc.set("ALBUM", vec!["Verified Album"]);
        vc.set("TRACKNUMBER", vec!["3"]);
        vc.set("DISCNUMBER", vec!["1"]);
        tag.write_to_path(&path).unwrap();
        verify_delivery(&path, &expected(200_000), true, 0.0).expect("portada PNG válida");
    }

    /// Minimal valid animated WebP container (16x16 canvas) with chosen payload length.
    fn animated_webp_with_payload(payload_len: usize) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(b"RIFF");
        data.extend_from_slice(&0u32.to_le_bytes());
        data.extend_from_slice(b"WEBP");
        data.extend_from_slice(b"VP8X");
        data.extend_from_slice(&10u32.to_le_bytes());
        data.push(0x02);
        data.extend_from_slice(&[0, 0, 0]);
        data.extend_from_slice(&[0x0F, 0x00, 0x00]);
        data.extend_from_slice(&[0x0F, 0x00, 0x00]);
        data.extend_from_slice(b"ANMF");
        data.extend_from_slice(&(payload_len as u32).to_le_bytes());
        // Frame header of 16 bytes + a VP8L sub-chunk that fills the rest (>= 24 bytes).
        let mut frame = vec![0u8; payload_len];
        if payload_len >= 24 {
            frame[16..20].copy_from_slice(b"VP8L");
            frame[20..24].copy_from_slice(&((payload_len - 24) as u32).to_le_bytes());
        }
        data.extend_from_slice(&frame);
        data
    }

    fn write_flac_with_cover(path: &Path, mime: &str, cover_bytes: Vec<u8>) {
        write_flac_with_duration(path, 200 * 44_100);
        let mut tag = metaflac::Tag::read_from_path(path).unwrap();
        let vc = tag.vorbis_comments_mut();
        vc.set("TITLE", vec!["Verified Track"]);
        vc.set("ARTIST", vec!["Verified Artist"]);
        vc.set("ALBUM", vec!["Verified Album"]);
        vc.set("TRACKNUMBER", vec!["3"]);
        vc.set("DISCNUMBER", vec!["1"]);
        tag.add_picture(mime, metaflac::block::PictureType::CoverFront, cover_bytes);
        tag.write_to_path(path).unwrap();
    }

    /// #623: FLAC accepts a valid animated WebP CoverFront (3.5 MB, real dims, <= 8 MB)
    /// when `require_cover` is set; oversized (> 8 MB), static WebP, and M4A/MP3 WebP are rejected.
    #[test]
    fn flac_accepts_a_valid_animated_webp_cover() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("animated.flac");
        let animated = animated_webp_with_payload(3_500_000);
        write_flac_with_cover(&path, "image/webp", animated.clone());

        let verified = verify_delivery_snapshot(&path, &expected(200_000), None, true, 0.0, None)
            .expect("animated WebP CoverFront satisfies require_cover");
        assert!(verified.delivered.has_valid_cover);

        // Oversized (> 8 MB) animated WebP must still fail require_cover.
        let oversized_path = dir.path().join("oversized-animated.flac");
        write_flac_with_cover(
            &oversized_path,
            "image/webp",
            animated_webp_with_payload(MAX_EMBEDDED_ANIMATED_WEBP_BYTES),
        );
        assert!(
            verify_delivery_snapshot(&oversized_path, &expected(200_000), None, true, 0.0, None)
                .is_err(),
            "animated WebP above 8 MB must be rejected"
        );

        // Static WebP (no ANMF / animation bit) is not accepted by FLAC verification.
        let mut static_webp = animated_webp_with_payload(0);
        static_webp[20] = 0x00;
        let static_path = dir.path().join("static-webp.flac");
        write_flac_with_cover(&static_path, "image/webp", static_webp);
        assert!(
            verify_delivery_snapshot(&static_path, &expected(200_000), None, true, 0.0, None)
                .is_err(),
            "static WebP must not pass require_cover"
        );

        // Static-only containers (M4A/MP3) use `is_valid_image_payload` directly.
        assert!(
            !is_valid_image_payload(&animated),
            "M4A/MP3 JPEG/PNG-only validator must keep rejecting WebP"
        );
    }

    #[test]
    fn tag_mismatch_and_format_tolerances() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("mismatch.flac");
        write_flac_with_duration(&path, 200 * 44_100);
        let mut tag = metaflac::Tag::default();
        let vc = tag.vorbis_comments_mut();
        vc.set("TITLE", vec!["Wrong Track"]);
        vc.set("ARTIST", vec!["verified artist "]); // casing/espacios: tolerado
        vc.set("TRACKNUMBER", vec!["7/12"]); // "3" esperado
        tag.write_to_path(&path).unwrap();

        let failures = verify_delivery(&path, &expected(200_000), false, 0.0).unwrap_err();
        assert!(failures.iter().any(|f| f.contains("tag 'title' mismatch")));
        assert!(failures
            .iter()
            .any(|f| f.contains("track number mismatch: file Some(7) vs catalog 3")));
        assert!(failures.iter().any(|f| f.contains("tag 'album' missing")));
        assert!(
            !failures.iter().any(|f| f.contains("artist")),
            "casing/espacios del artista se toleran: {failures:?}"
        );

        // Catálogo sin número de disco no exige DISCNUMBER.
        let partial = ExpectedDelivery {
            disc_number: None,
            ..expected(200_000)
        };
        let failures = verify_delivery(&path, &partial, false, 0.0).unwrap_err();
        assert!(!failures.iter().any(|f| f.contains("disc")));
    }

    /// #338: el caso que la duración de cabecera SÍ cubre — un preview o un
    /// fichero equivocado trae su propia cabecera más corta que el catálogo.
    #[test]
    fn shorter_header_detects_preview_or_wrong_file() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("preview.flac");
        write_flac_with_duration(&path, 30 * 44_100);
        let failures = verify_delivery(&path, &duration_only(200_000), false, 0.0).unwrap_err();
        assert!(failures
            .iter()
            .any(|f| f.contains("duration out of tolerance")));
    }

    #[test]
    fn mp3_tags_are_read_and_verified_with_the_shared_id3_writer() {
        use crate::download::id3_writer::{Mp3Cover, Mp3Tags};

        // Frame MPEG mínimo: basta para que el detector lo reconozca como MP3.
        const MINIMAL_MP3: &[u8] = &[0xFF, 0xFB, 0x90, 0x64, 0, 0, 0, 0];
        const PNG_COVER: &[u8] = &[
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H',
            b'D', b'R',
        ];

        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("soundcloud.mp3");
        std::fs::write(&path, MINIMAL_MP3).unwrap();

        // D16: MP3 ya tiene lector. Un MP3 sin tag no se salta: los tags que
        // el catálogo declara son exigibles.
        assert!(matches!(
            read_delivered_tags(&path),
            TagReadOutcome::Readable(_)
        ));
        let failures = verify_delivery(&path, &expected(0), false, 0.0).unwrap_err();
        assert!(failures.iter().any(|f| f.contains("tag 'title' missing")));
        assert!(failures.iter().any(|f| f.contains("tag 'artist' missing")));
        assert!(failures.iter().any(|f| f.contains("tag 'album' missing")));

        // Con el escritor compartido, el gate verifica los tags y el APIC.
        let tags = Mp3Tags {
            title: Some("Verified Track".to_string()),
            artist: Some("Verified Artist".to_string()),
            album: Some("Verified Album".to_string()),
            track_number: Some(3),
            disc_number: Some(1),
            cover: Some(Mp3Cover::from_bytes(PNG_COVER.to_vec()).unwrap()),
            ..Mp3Tags::default()
        };
        crate::download::id3_writer::apply_and_verify_mp3_tags(&path, &tags).unwrap();
        verify_delivery(&path, &expected(0), true, 0.0)
            .expect("MP3 con ID3 y portada pasa el gate");
    }

    /// #338: un FLAC no vacío que metaflac no puede parsear ya no pasa el
    /// gate por falta de evidencia: es un formato con lector y la lectura
    /// falló, así que falla cerrado.
    #[test]
    fn unreadable_flac_fails_closed() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("corrupt.flac");
        std::fs::write(&path, b"fLaC-not-a-parseable-tag-chain").unwrap();

        assert!(matches!(
            read_delivered_tags(&path),
            TagReadOutcome::Unreadable(_)
        ));
        let failures = verify_delivery(&path, &duration_only(200_000), false, 0.0).unwrap_err();
        assert!(
            failures
                .iter()
                .any(|f| f.contains("tags unreadable in a format that declares a reader")),
            "fallo cerrado esperado, obtuve: {failures:?}"
        );
    }

    /// #338: lo mismo para M4A: mp4ameta no puede parsear el contenedor y el
    /// gate no lo trata como «sin lector».
    #[test]
    fn unreadable_m4a_fails_closed() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("corrupt.m4a");
        std::fs::write(&path, b"not-an-mp4-container").unwrap();

        assert!(matches!(
            read_delivered_tags(&path),
            TagReadOutcome::Unreadable(_)
        ));
        let failures = verify_delivery(&path, &duration_only(200_000), false, 0.0).unwrap_err();
        assert!(
            failures
                .iter()
                .any(|f| f.contains("tags unreadable in a format that declares a reader")),
            "fallo cerrado esperado, obtuve: {failures:?}"
        );
    }

    /// #607: fixture de los casos reales de la auditoría (#605). El fichero
    /// lleva los tags que escribió el pipeline (el ARTIST es el primer crédito
    /// del proveedor); `expected` es lo que promete el catálogo.
    fn write_flac_with_delivered_tags(path: &Path, title: &str, artist: &str) {
        write_flac_with_duration(path, 200 * 44_100);
        let mut tag = metaflac::Tag::default();
        let vc = tag.vorbis_comments_mut();
        vc.set("TITLE", vec![title]);
        vc.set("ARTIST", vec![artist]);
        tag.write_to_path(path).unwrap();
    }

    fn expected_with(title: &str, artist: &str) -> ExpectedDelivery {
        ExpectedDelivery {
            title: title.to_string(),
            artist: artist.to_string(),
            ..ExpectedDelivery::default()
        }
    }

    fn assert_real_case_passes(
        file_title: &str,
        file_artist: &str,
        catalog_title: &str,
        catalog_artist: &str,
    ) {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("case.flac");
        write_flac_with_delivered_tags(&path, file_title, file_artist);
        verify_delivery(
            &path,
            &expected_with(catalog_title, catalog_artist),
            false,
            0.0,
        )
        .unwrap_or_else(|failures| {
            panic!("el caso real '{file_title}' / '{file_artist}' debe pasar el gate: {failures:?}")
        });
    }

    fn assert_real_case_rejects(
        file_title: &str,
        file_artist: &str,
        catalog_title: &str,
        catalog_artist: &str,
        motivo: &str,
    ) {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("case.flac");
        write_flac_with_delivered_tags(&path, file_title, file_artist);
        let failures = verify_delivery(
            &path,
            &expected_with(catalog_title, catalog_artist),
            false,
            0.0,
        )
        .unwrap_err();
        assert!(
            failures.iter().any(|f| f.contains("mismatch")),
            "debe haber un mismatch de tag ({motivo}), obtuve: {failures:?}"
        );
    }

    /// Casos reales de la auditoría (#605, #607): el fichero lleva los tags
    /// que escribió el pipeline (el ARTIST es el primer crédito del proveedor)
    /// y el catálogo promete otra grafía. Todos deben pasar el gate.
    #[test]
    fn real_catalog_cases_pass_the_gate() {
        let cases = [
            // q177: catálogo «1979 - Remastered 2012», fichero «1979»; el
            // catálogo también acredita la variante «The Smashing Pumpkins».
            (
                "1979",
                "Smashing Pumpkins",
                "1979 - Remastered 2012",
                "Smashing Pumpkins, The Smashing Pumpkins",
            ),
            // q244: «96 Tears» vs «96 Tears - Mono»; el atributo de mezcla de
            // palabra entera es un calificativo, no otra grabación.
            (
                "96 Tears",
                "? And The Mysterians",
                "96 Tears - Mono",
                "? And The Mysterians, ? & The Mysterians",
            ),
            // q207: «25 O'Clock» con apóstrofo vs «25 O'Clock - 2001 Mix».
            (
                "25 O'Clock",
                "The Dukes Of Stratosphear",
                "25 O'Clock - 2001 Mix",
                "The Dukes Of Stratosphear",
            ),
            // q205: el catálogo clásico antepone el compositor y acredita
            // «intérprete, compositor».
            (
                "24 Preludes, Op. 28: No. 15 in D-Flat Major \"Raindrop\"",
                "Nikolai Lugansky",
                "Chopin: 24 Preludes, Op. 28: No. 15 in D-Flat Major \"Raindrop\"",
                "Nikolai Lugansky, Frédéric Chopin",
            ),
            // q160: «★» es el título real de Bowie; el catálogo trae el alias
            // «Blackstar».
            ("★", "David Bowie", "Blackstar", "David Bowie"),
            // q206: el fichero acredita solo al artista principal de un
            // crédito doble.
            ("25grad", "01099", "25grad", "01099, Kasi"),
            // q200: feat. acreditado en el catálogo, fichero solo con el
            // artista principal.
            ("23", "Highly Suspect", "23", "Highly Suspect, Sasha Dobson"),
            // q237: variante con y sin diacrítico del mismo nombre.
            (
                "7 heures du matin",
                "Jacqueline Taïeb",
                "7 heures du matin",
                "Jacqueline Taïeb, Jacqueline Taieb",
            ),
            // q229: nombre cirílico como crédito inicial.
            ("520", "Дельфин", "520", "Дельфин, Dolphin"),
            // q239: banda cuyo nombre entero lleva comas; el catálogo añade
            // una variante con «&». La comparación nunca parte por comas.
            (
                "80s Life",
                "The Good, The Bad and The Queen",
                "80s Life",
                "The Good, The Bad and The Queen, The Good, the Bad & the Queen",
            ),
        ];
        for (file_title, file_artist, catalog_title, catalog_artist) in cases {
            assert_real_case_passes(file_title, file_artist, catalog_title, catalog_artist);
        }
    }

    /// Casos negativos (#607, #609): variantes de grabación, prefijos de
    /// sección y créditos parciales no acreditan la entrega.
    #[test]
    fn negative_cases_are_still_rejected() {
        let cases = [
            // Un título totalmente distinto sigue rechazándose.
            (
                "Verified Track",
                "Verified Artist",
                "Some Other Song",
                "Verified Artist",
                "título distinto",
            ),
            // Una variante real de grabación («- Live») no es un
            // calificativo de edición.
            (
                "Yesterday",
                "The Beatles",
                "Yesterday - Live",
                "The Beatles",
                "toma en directo",
            ),
            // Tampoco «(Remix)».
            (
                "Yesterday",
                "The Beatles",
                "Yesterday (Remix)",
                "The Beatles",
                "remezcla",
            ),
            // Ni un crédito largo de remezcla entre corchetes.
            (
                "Blue (Da Ba Dee) (DJ Ponte Ice Pop Mix)",
                "Eiffel 65",
                "Blue (Da Ba Dee)",
                "Eiffel 65",
                "crédito de remezcla entre corchetes",
            ),
            // #609: un paréntesis que mezcla un calificativo editorial con un
            // descriptor de grabación no es un calificativo entero. «Live
            // Remastered» sigue siendo una toma en directo remasterizada, no
            // «Yesterday».
            (
                "Yesterday",
                "The Beatles",
                "Yesterday (Live Remastered 2009)",
                "The Beatles",
                "live + remaster",
            ),
            // #609: «Part 1:» numera una sección de la obra, no firma un rol
            // de compositor.
            (
                "Arrival",
                "ABBA",
                "Part 1: Arrival",
                "ABBA",
                "prefijo de sección, no de rol",
            ),
            (
                "Arrival",
                "ABBA",
                "Act II: Arrival",
                "ABBA",
                "prefijo de sección, no de rol",
            ),
            // Un fragmento del nombre de una banda con comas no acredita al
            // artista (el riesgo que evita no partir por comas).
            (
                "80s Life",
                "The Bad and The Queen",
                "80s Life",
                "The Good, The Bad and The Queen",
                "fragmento de un nombre con comas",
            ),
            // El artista secundario de un crédito no acredita la entrega
            // cuando el fichero no menciona al principal.
            (
                "23",
                "Sasha Dobson",
                "23",
                "Highly Suspect, Sasha Dobson",
                "feat. solo",
            ),
            // Artista totalmente distinto.
            (
                "Verified Track",
                "Other Artist",
                "Verified Track",
                "Verified Artist",
                "artista distinto",
            ),
        ];
        for (file_title, file_artist, catalog_title, catalog_artist, motivo) in cases {
            assert_real_case_rejects(
                file_title,
                file_artist,
                catalog_title,
                catalog_artist,
                motivo,
            );
        }
    }

    /// #627: escribe un FLAC sintético con la evidencia de release del ítem
    /// entregado. Sin ffmpeg ni fixtures externos.
    fn write_flac_with_release_tags(
        path: &Path,
        title: &str,
        album: &str,
        track_number: u32,
        disc_number: u32,
        isrc: &str,
    ) {
        write_flac_with_duration(path, 200 * 44_100);
        let track = track_number.to_string();
        let disc = disc_number.to_string();
        let mut tag = metaflac::Tag::read_from_path(path).unwrap();
        let vc = tag.vorbis_comments_mut();
        vc.set("TITLE", vec![title]);
        vc.set("ARTIST", vec!["Radiohead"]);
        vc.set("ALBUM", vec![album]);
        vc.set("TRACKNUMBER", vec![track.as_str()]);
        vc.set("DISCNUMBER", vec![disc.as_str()]);
        vc.set("ISRC", vec![isrc]);
        tag.write_to_path(path).unwrap();
    }

    fn compilation_catalog() -> ExpectedDelivery {
        ExpectedDelivery {
            title: "Everything In Its Right Place".to_string(),
            artist: "Radiohead".to_string(),
            album: Some("The Best Of".to_string()),
            track_number: Some(11),
            disc_number: Some(2),
            isrc: Some("GBAYE0000001".to_string()),
            catalog_duration_ms: Some(200_000),
        }
    }

    fn delivered_item() -> DeliveredItemEvidence {
        DeliveredItemEvidence {
            isrc: Some("GBAYE0000001".to_string()),
            album: Some("Kid A".to_string()),
            release_kind: ReleaseKind::Album,
            duration_secs: None,
        }
    }

    /// #627: el catálogo sitúa la grabación en una recopilación (pista 11,
    /// disco 2) y el ítem entregado es su versión de álbum (pista 8, disco 1).
    /// Con el mismo ISRC y el título calificado igual, la preferencia de
    /// edición manda: álbum, pista y disco del catálogo no son gates entre
    /// releases distintos (ED-03).
    #[test]
    fn album_delivery_of_a_compilation_recording_passes_the_gate() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("kid-a.flac");
        write_flac_with_release_tags(
            &path,
            "Everything In Its Right Place",
            "Kid A",
            8,
            1,
            "GBAYE0000001",
        );

        let verified = verify_delivery_snapshot(
            &path,
            &compilation_catalog(),
            Some(&delivered_item()),
            false,
            0.0,
            None,
        )
        .unwrap_or_else(|failure| {
            panic!(
                "la versión de álbum de la misma grabación debe pasar: {:?}",
                failure.failures()
            )
        });
        assert_eq!(verified.delivered.album.as_deref(), Some("Kid A"));
        assert_eq!(
            verified.delivered.isrc.as_deref(),
            Some("GBAYE0000001"),
            "el ISRC físico se relee del fichero"
        );
    }

    /// #627/ED-04: mismo ISRC pero el título calificado del catálogo nombra
    /// otra grabación (directo) y el fichero no. No se acepta ni se rechaza en
    /// silencio: el gate devuelve revisión con la evidencia de ambos lados.
    #[test]
    fn title_qualifier_difference_goes_to_manual_review() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("true-love-waits.flac");
        write_flac_with_release_tags(
            &path,
            "True Love Waits",
            "I Might Be Wrong",
            4,
            1,
            "GBAYE0100002",
        );

        let expected = ExpectedDelivery {
            title: "True Love Waits - Live at Oslo Spektrum, Oslo, Norway, 9/9/2001".to_string(),
            artist: "Radiohead".to_string(),
            album: Some("The Best Of".to_string()),
            track_number: Some(4),
            disc_number: Some(1),
            isrc: Some("GBAYE0100002".to_string()),
            catalog_duration_ms: Some(200_000),
        };
        let item = DeliveredItemEvidence {
            isrc: Some("GBAYE0100002".to_string()),
            album: Some("I Might Be Wrong".to_string()),
            release_kind: ReleaseKind::Album,
            duration_secs: None,
        };

        let evidence =
            match verify_delivery_snapshot(&path, &expected, Some(&item), false, 0.0, None) {
                Err(DeliveryFailure::NeedsReview(evidence)) => evidence,
                other => panic!("un choque de calificador debe ir a revisión: {other:?}"),
            };
        let joined = evidence.join("; ");
        assert!(
            joined.contains("True Love Waits") && joined.contains("Live at Oslo Spektrum"),
            "la revisión conserva las dos versiones del título: {joined}"
        );
        assert!(
            joined.contains("GBAYE0100002"),
            "la revisión conserva el ISRC: {joined}"
        );
    }

    /// #664: el catálogo sitúa la pista en su álbum y lo entregado es la misma
    /// grabación en una recopilación. El gate no la da por buena.
    #[test]
    fn compilation_delivered_instead_of_the_album_goes_to_review() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("hits.flac");
        write_flac_with_release_tags(
            &path,
            "Everything In Its Right Place",
            "Now That's What I Call Hits",
            3,
            1,
            "GBAYE0000001",
        );
        let item = DeliveredItemEvidence {
            isrc: Some("GBAYE0000001".to_string()),
            album: Some("Now That's What I Call Hits".to_string()),
            release_kind: ReleaseKind::Compilation,
            duration_secs: None,
        };

        let outcome =
            verify_delivery_snapshot(&path, &compilation_catalog(), Some(&item), false, 0.0, None);
        match outcome {
            Err(DeliveryFailure::NeedsReview(evidence)) => assert!(
                evidence.join("; ").contains("delivered compilation"),
                "{evidence:?}"
            ),
            other => panic!("la recopilación debe ir a revisión: {other:?}"),
        }
    }

    // ---- #796: el gate acepta entregas válidas que el catálogo graba distinto ----

    /// ISRC sintético de la grabación en los casos de #796 (no es de ninguna
    /// pista real).
    const SAME_RECORDING_ISRC: &str = "GBAYE0000796";

    fn write_flac_for_identity_case(
        path: &Path,
        title: &str,
        artist: &str,
        isrc: Option<&str>,
        total_samples: u64,
    ) {
        write_flac_with_duration(path, total_samples);
        let mut tag = metaflac::Tag::read_from_path(path).unwrap();
        let vc = tag.vorbis_comments_mut();
        vc.set("TITLE", vec![title]);
        vc.set("ARTIST", vec![artist]);
        if let Some(isrc) = isrc {
            vc.set("ISRC", vec![isrc]);
        }
        tag.write_to_path(path).unwrap();
    }

    /// El proveedor entregó la grabación que el catálogo promete: mismo ISRC en
    /// el catálogo, en el ítem de la API y en el fichero.
    fn gate_with_matching_isrc(
        file_title: &str,
        file_artist: &str,
        catalog_title: &str,
        catalog_artist: &str,
    ) -> Result<VerifiedDelivery, DeliveryFailure> {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("case.flac");
        write_flac_for_identity_case(
            &path,
            file_title,
            file_artist,
            Some(SAME_RECORDING_ISRC),
            200 * 44_100,
        );
        let expected = ExpectedDelivery {
            isrc: Some(SAME_RECORDING_ISRC.to_string()),
            catalog_duration_ms: Some(200_000),
            ..expected_with(catalog_title, catalog_artist)
        };
        let item = DeliveredItemEvidence {
            isrc: Some(SAME_RECORDING_ISRC.to_string()),
            album: None,
            release_kind: ReleaseKind::Album,
            duration_secs: None,
        };
        verify_delivery_snapshot(&path, &expected, Some(&item), false, 0.0, None)
    }

    /// Sin evidencia de ISRC: ni el catálogo ni el ítem entregado lo traen.
    fn gate_without_isrc(
        file_title: &str,
        file_artist: &str,
        catalog_title: &str,
        catalog_artist: &str,
    ) -> Result<VerifiedDelivery, DeliveryFailure> {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("case.flac");
        write_flac_for_identity_case(&path, file_title, file_artist, None, 200 * 44_100);
        let expected = ExpectedDelivery {
            catalog_duration_ms: Some(200_000),
            ..expected_with(catalog_title, catalog_artist)
        };
        verify_delivery_snapshot(&path, &expected, None, false, 0.0, None)
    }

    fn assert_accepted(outcome: Result<VerifiedDelivery, DeliveryFailure>, case: &str) {
        if let Err(failure) = outcome {
            panic!("{case}: la entrega válida debe pasar el gate: {failure:?}");
        }
    }

    fn rejected_failures(outcome: Result<VerifiedDelivery, DeliveryFailure>) -> Vec<String> {
        match outcome {
            Err(DeliveryFailure::Rejected(failures)) => failures,
            other => panic!("se esperaba un rechazo, obtuve: {other:?}"),
        }
    }

    /// #796 caso 1: con el mismo ISRC, el fichero lleva el título base y el
    /// catálogo le añade la versión que el proveedor guarda en otro campo.
    #[test]
    fn same_isrc_accepts_a_file_title_without_the_catalog_version_suffix() {
        let cases = [
            ("Sorry", "Sorry - Acoustic"),
            ("Real Love Song", "Real Love Song - Alternative Version"),
            ("Particles", "Particles - Piano Version"),
            ("MacArthur Park", "MacArthur Park - Single Version"),
            (
                "Welcome to the DCC",
                "Welcome to the DCC - Fred Falke Remix",
            ),
            (
                "Straight Outta Compton",
                "Straight Outta Compton - Extended Mix / Edit",
            ),
            (
                "Life's Coming in Slow",
                "Life's Coming in Slow - from GRAN TURISMO 7",
            ),
            (
                "I Knew It, I Knew You",
                "I Knew It, I Knew You - From \"Toy Story 5\"",
            ),
            ("Paris", "Paris (Aeroplane Remix)"),
            ("Paris", "Paris [Aeroplane Remix]"),
        ];
        for (file_title, catalog_title) in cases {
            assert_accepted(
                gate_with_matching_isrc(
                    file_title,
                    "Verified Artist",
                    catalog_title,
                    "Verified Artist",
                ),
                &format!("'{file_title}' vs '{catalog_title}'"),
            );
        }
    }

    /// #796 caso 2: solo cambia el apoyo de la versión (corchetes, paréntesis
    /// o guion). Son las mismas palabras, así que no hace falta ISRC.
    #[test]
    fn punctuation_only_title_difference_passes() {
        let cases = [
            ("LOYAL [Remix]", "LOYAL - Remix"),
            ("LOYAL - Remix", "LOYAL [Remix]"),
            ("LOYAL (Remix)", "LOYAL - Remix"),
            (
                "You Oughta Know (Live / Unplugged)",
                "You Oughta Know - Live / Unplugged",
            ),
            (
                "You Oughta Know - Live / Unplugged",
                "You Oughta Know (Live / Unplugged)",
            ),
        ];
        for (file_title, catalog_title) in cases {
            assert_accepted(
                gate_without_isrc(
                    file_title,
                    "Verified Artist",
                    catalog_title,
                    "Verified Artist",
                ),
                &format!("'{file_title}' vs '{catalog_title}'"),
            );
        }
    }

    /// #796 caso 3: el crédito del catálogo se compara como conjunto de
    /// artistas, no como cadena.
    #[test]
    fn artist_credit_is_compared_as_a_set_of_names() {
        let cases = [
            // El catálogo repite el mismo artista (11 pistas reales).
            (
                "Albert Hammond Jr.",
                "Albert Hammond Jr, Albert Hammond Jr.",
            ),
            ("Albert Hammond Jr", "Albert Hammond Jr., Albert Hammond Jr"),
            // Mismo conjunto con otro orden y otro separador.
            ("B & A", "A, B"),
            ("A; B", "B feat. A"),
            ("A x B", "B, A"),
            // Con una coma final o mayúsculas distintas.
            ("Verified Artist,", "verified artist"),
            // El artista del fichero encabeza el crédito.
            ("Albert Hammond Jr.", "Albert Hammond Jr., Someone Else"),
        ];
        for (file_artist, catalog_artist) in cases {
            assert_accepted(
                gate_without_isrc(
                    "Verified Track",
                    file_artist,
                    "Verified Track",
                    catalog_artist,
                ),
                &format!("'{file_artist}' vs '{catalog_artist}'"),
            );
        }
    }

    /// #796 caso 3: el artista del fichero es uno de los del catálogo. La
    /// evidencia es el ISRC coincidente; sin él, un artista que solo comparte
    /// el crédito sigue sin acreditar la entrega (#609).
    #[test]
    fn same_isrc_accepts_an_artist_that_is_one_of_the_catalog_credits() {
        let cases = [
            ("Reza Safinia", "Nothing But Thieves, Reza Safinia"),
            ("Highly Suspect", "Nothing But Thieves, Highly Suspect"),
        ];
        for (file_artist, catalog_artist) in cases {
            assert_accepted(
                gate_with_matching_isrc(
                    "Verified Track",
                    file_artist,
                    "Verified Track",
                    catalog_artist,
                ),
                &format!("'{file_artist}' vs '{catalog_artist}' con ISRC"),
            );
            let failures = rejected_failures(gate_without_isrc(
                "Verified Track",
                file_artist,
                "Verified Track",
                catalog_artist,
            ));
            assert!(
                failures.iter().any(|f| f.contains("tag 'artist' mismatch")),
                "sin ISRC '{file_artist}' sigue sin acreditar la entrega: {failures:?}"
            );
        }
    }

    /// #796 caso 4: acentos y mayúsculas no cambian al artista, en ninguno de
    /// los dos sentidos ni con el acento descompuesto (NFD).
    #[test]
    fn accents_and_case_do_not_change_the_artist() {
        let cases = [
            ("Héroes del Silencio", "Heroes Del Silencio"),
            ("Heroes Del Silencio", "Héroes del Silencio"),
            ("He\u{301}roes del Silencio", "Heroes Del Silencio"),
            ("HÉROES DEL SILENCIO", "heroes del silencio"),
        ];
        for (file_artist, catalog_artist) in cases {
            assert_accepted(
                gate_without_isrc(
                    "Verified Track",
                    file_artist,
                    "Verified Track",
                    catalog_artist,
                ),
                &format!("'{file_artist}' vs '{catalog_artist}'"),
            );
        }
    }

    /// #796 caso 5: el catálogo acredita a otro alias del artista pero el ítem
    /// entregado trae el ISRC esperado. El desajuste de artista no rechaza.
    #[test]
    fn same_isrc_accepts_an_artist_alias() {
        let cases = [
            ("The Supremes", "Diana Ross & The Supremes"),
            ("THE DRIVER ERA", "Ross Lynch"),
        ];
        for (file_artist, catalog_artist) in cases {
            assert_accepted(
                gate_with_matching_isrc(
                    "Verified Track",
                    file_artist,
                    "Verified Track",
                    catalog_artist,
                ),
                &format!("'{file_artist}' vs '{catalog_artist}' con ISRC"),
            );
        }
    }

    /// #796: la concesión por ISRC cubre un alias, no un fichero sin tag de
    /// artista, y no abre la puerta a otro ISRC.
    #[test]
    fn same_isrc_alias_allowance_needs_an_artist_tag_and_the_expected_isrc() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("case.flac");
        write_flac_with_duration(&path, 200 * 44_100);
        let mut tag = metaflac::Tag::read_from_path(&path).unwrap();
        tag.vorbis_comments_mut()
            .set("TITLE", vec!["Verified Track"]);
        tag.write_to_path(&path).unwrap();
        let expected = ExpectedDelivery {
            isrc: Some(SAME_RECORDING_ISRC.to_string()),
            catalog_duration_ms: Some(200_000),
            ..expected_with("Verified Track", "Ross Lynch")
        };
        let same_isrc = DeliveredItemEvidence {
            isrc: Some(SAME_RECORDING_ISRC.to_string()),
            album: None,
            release_kind: ReleaseKind::Album,
            duration_secs: None,
        };
        let failures = rejected_failures(verify_delivery_snapshot(
            &path,
            &expected,
            Some(&same_isrc),
            false,
            0.0,
            None,
        ));
        assert!(
            failures.iter().any(|f| f.contains("tag 'artist' missing")),
            "un fichero sin tag de artista no es un alias: {failures:?}"
        );

        let other_isrc = DeliveredItemEvidence {
            isrc: Some("GBAYE0000797".to_string()),
            ..same_isrc
        };
        write_flac_for_identity_case(
            &path,
            "Verified Track",
            "THE DRIVER ERA",
            None,
            200 * 44_100,
        );
        let failures = rejected_failures(verify_delivery_snapshot(
            &path,
            &expected,
            Some(&other_isrc),
            false,
            0.0,
            None,
        ));
        assert!(
            failures.iter().any(|f| f.contains("tag 'artist' mismatch")),
            "con otro ISRC el alias no se acepta: {failures:?}"
        );
    }

    /// #796: una duración fuera de tolerancia sin otra evidencia sigue
    /// rechazándose (150,8 s frente a 156,2 s del catálogo).
    #[test]
    fn duration_out_of_tolerance_is_still_rejected_without_other_evidence() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("short.flac");
        write_flac_for_identity_case(
            &path,
            "Verified Track",
            "Verified Artist",
            None,
            6_650_280, // 150,8 s a 44,1 kHz
        );
        let expected = ExpectedDelivery {
            catalog_duration_ms: Some(156_200),
            ..expected_with("Verified Track", "Verified Artist")
        };
        let failures = rejected_failures(verify_delivery_snapshot(
            &path, &expected, None, false, 0.0, None,
        ));
        assert!(
            failures
                .iter()
                .any(|f| f.contains("duration out of tolerance")),
            "{failures:?}"
        );
    }

    /// #796: un artista distinto sin ISRC coincidente sigue rechazándose: sin
    /// ítem entregado, con un ítem sin ISRC y con un ISRC de otra grabación.
    #[test]
    fn different_artist_without_a_matching_isrc_is_still_rejected() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("case.flac");
        write_flac_for_identity_case(
            &path,
            "Verified Track",
            "Other Artist",
            Some(SAME_RECORDING_ISRC),
            200 * 44_100,
        );
        let expected = ExpectedDelivery {
            isrc: Some(SAME_RECORDING_ISRC.to_string()),
            catalog_duration_ms: Some(200_000),
            ..expected_with("Verified Track", "Verified Artist")
        };
        let items = [
            None,
            Some(DeliveredItemEvidence {
                isrc: None,
                album: None,
                release_kind: ReleaseKind::Album,
                duration_secs: None,
            }),
            Some(DeliveredItemEvidence {
                isrc: Some("GBAYE0000797".to_string()),
                album: None,
                release_kind: ReleaseKind::Album,
                duration_secs: None,
            }),
        ];
        for item in items {
            let failures = rejected_failures(verify_delivery_snapshot(
                &path,
                &expected,
                item.as_ref(),
                false,
                0.0,
                None,
            ));
            assert!(
                failures.iter().any(|f| f.contains("tag 'artist' mismatch")),
                "item {item:?}: {failures:?}"
            );
        }
    }

    /// #796: con el mismo ISRC, un título que no es el del catálogo más una
    /// versión sigue en revisión manual; sin ISRC, ni el sufijo de versión
    /// acredita la entrega.
    #[test]
    fn title_that_is_not_a_version_prefix_still_needs_manual_review() {
        let cases = [
            // Otro título.
            ("Some Other Song", "Sorry - Acoustic"),
            // Prefijo de texto, no de palabra: «Sorry» no es «Sorrybody».
            ("Sorry", "Sorrybody - Acoustic"),
            // El resto no abre una versión (ni « - », ni «(», ni «[»).
            ("Sorry", "Sorry Not Sorry"),
            // Una versión en directo nombra otra grabación (#627/ED-04).
            ("Sorry", "Sorry - Live at Wembley"),
            ("Sorry", "Sorry (Live)"),
            // El fichero lleva más que el catálogo: no es un prefijo.
            ("Sorry - Acoustic", "Sorry"),
        ];
        for (file_title, catalog_title) in cases {
            match gate_with_matching_isrc(
                file_title,
                "Verified Artist",
                catalog_title,
                "Verified Artist",
            ) {
                Err(DeliveryFailure::NeedsReview(evidence)) => assert!(
                    evidence
                        .iter()
                        .any(|e| e.contains("same recording ISRC") && e.contains("title")),
                    "'{file_title}' vs '{catalog_title}': {evidence:?}"
                ),
                other => {
                    panic!("'{file_title}' vs '{catalog_title}' debe ir a revisión: {other:?}")
                }
            }
        }
        // Sin ISRC que lo respalde, el sufijo de versión sigue siendo un título
        // distinto.
        let failures = rejected_failures(gate_without_isrc(
            "Sorry",
            "Verified Artist",
            "Sorry - Acoustic",
            "Verified Artist",
        ));
        assert!(
            failures.iter().any(|f| f.contains("tag 'title' mismatch")),
            "{failures:?}"
        );
    }

    // ---- #831: rechazos que no eran válidos (sufijo de versión, ISRC por edición) ----

    /// FLAC sintético con título, artista, álbum e ISRC de la entrega y una
    /// duración en segundos. Sin ffmpeg ni fixtures externos.
    fn write_flac_for_edition_case(
        path: &Path,
        title: &str,
        artist: &str,
        album: &str,
        isrc: &str,
        seconds: u64,
    ) {
        write_flac_with_duration(path, seconds * 44_100);
        let mut tag = metaflac::Tag::read_from_path(path).unwrap();
        let vc = tag.vorbis_comments_mut();
        vc.set("TITLE", vec![title]);
        vc.set("ARTIST", vec![artist]);
        vc.set("ALBUM", vec![album]);
        vc.set("ISRC", vec![isrc]);
        tag.write_to_path(path).unwrap();
    }

    fn edition_catalog(title: &str, artist: &str, album: &str, isrc: &str) -> ExpectedDelivery {
        ExpectedDelivery {
            title: title.to_string(),
            artist: artist.to_string(),
            album: Some(album.to_string()),
            isrc: Some(isrc.to_string()),
            catalog_duration_ms: Some(200_000),
            ..ExpectedDelivery::default()
        }
    }

    fn edition_item(album: &str, isrc: &str, kind: ReleaseKind) -> DeliveredItemEvidence {
        DeliveredItemEvidence {
            isrc: Some(isrc.to_string()),
            album: Some(album.to_string()),
            release_kind: kind,
            duration_secs: None,
        }
    }

    /// #831: «Celebration» y «Celebration (Deluxe Version)» son el mismo álbum
    /// con sufijo de versión: la entrega no es «una recopilación distinta».
    #[test]
    fn a_version_suffix_on_the_album_is_not_another_compilation() {
        for (delivered_album, catalog_album) in [
            ("Celebration", "Celebration (Deluxe Version)"),
            ("Celebration (Deluxe Version)", "Celebration"),
            ("Celebration", "Celebration - Expanded Edition"),
            ("Celebration", "Celebration [Remastered 2012]"),
        ] {
            let dir = tempfile::TempDir::new().unwrap();
            let path = dir.path().join("celebration.flac");
            write_flac_for_edition_case(
                &path,
                "Celebration",
                "Madonna",
                delivered_album,
                "USWB10901001",
                200,
            );
            let outcome = verify_delivery_snapshot(
                &path,
                &edition_catalog("Celebration", "Madonna", catalog_album, "USWB10901001"),
                Some(&edition_item(
                    delivered_album,
                    "USWB10901001",
                    ReleaseKind::Compilation,
                )),
                false,
                0.0,
                None,
            );
            assert!(
                outcome.is_ok(),
                "'{delivered_album}' vs '{catalog_album}' debe pasar: {outcome:?}"
            );
        }
    }

    /// #831: lo que sigue siendo una recopilación distinta sigue yendo a
    /// revisión, y un sufijo que no es de versión no se quita.
    #[test]
    fn a_different_compilation_still_goes_to_review() {
        for (delivered_album, catalog_album) in [
            ("Celebration", "Greatest Hits"),
            ("Celebration Live", "Celebration (Deluxe Version)"),
        ] {
            let dir = tempfile::TempDir::new().unwrap();
            let path = dir.path().join("celebration.flac");
            write_flac_for_edition_case(
                &path,
                "Celebration",
                "Madonna",
                delivered_album,
                "USWB10901001",
                200,
            );
            let outcome = verify_delivery_snapshot(
                &path,
                &edition_catalog("Celebration", "Madonna", catalog_album, "USWB10901001"),
                Some(&edition_item(
                    delivered_album,
                    "USWB10901001",
                    ReleaseKind::Compilation,
                )),
                false,
                0.0,
                None,
            );
            match outcome {
                Err(DeliveryFailure::NeedsReview(evidence)) => assert!(
                    evidence.join("; ").contains("delivered compilation"),
                    "{evidence:?}"
                ),
                other => {
                    panic!("'{delivered_album}' vs '{catalog_album}' debe ir a revisión: {other:?}")
                }
            }
        }
    }

    /// #831 (Clancy): la misma grabación del mismo artista y álbum en dos
    /// ediciones con ISRC distintos. Título, artista, álbum y duración (±2 s)
    /// coinciden: se acepta.
    #[test]
    fn a_different_isrc_between_editions_of_the_same_album_is_accepted() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("next-semester.flac");
        write_flac_for_edition_case(
            &path,
            "Next Semester",
            "twenty one pilots",
            "Clancy",
            "USAT22402001",
            201,
        );
        let outcome = verify_delivery_snapshot(
            &path,
            &edition_catalog(
                "Next Semester",
                "twenty one pilots",
                "Clancy",
                "USAT22401701",
            ),
            Some(&edition_item("Clancy", "USAT22402001", ReleaseKind::Album)),
            false,
            0.0,
            None,
        );
        assert!(
            outcome.is_ok(),
            "la misma grabación debe pasar: {outcome:?}"
        );
    }

    /// #831: el ISRC distinto solo se perdona con las cuatro evidencias. Quitar
    /// cualquiera deja el rechazo.
    #[test]
    fn a_different_isrc_is_still_rejected_without_the_full_evidence() {
        let item_isrc = "USAT22402001";
        let catalog_isrc = "USAT22401701";
        // (título del fichero, álbum del fichero, álbum del ítem, segundos)
        let cases = [
            // Duración fuera de ±2 s.
            ("Next Semester", "Clancy", "Clancy", 207),
            // ISRC y álbum distintos.
            ("Next Semester", "Scaled And Icy", "Scaled And Icy", 200),
            // Otra grabación: versión en directo con ISRC distinto.
            ("Next Semester - Live", "Clancy", "Clancy", 200),
        ];
        for (title, file_album, item_album, seconds) in cases {
            let dir = tempfile::TempDir::new().unwrap();
            let path = dir.path().join("case.flac");
            write_flac_for_edition_case(
                &path,
                title,
                "twenty one pilots",
                file_album,
                item_isrc,
                seconds,
            );
            let failures = rejected_failures(verify_delivery_snapshot(
                &path,
                &edition_catalog("Next Semester", "twenty one pilots", "Clancy", catalog_isrc),
                Some(&edition_item(item_album, item_isrc, ReleaseKind::Album)),
                false,
                0.0,
                None,
            ));
            assert!(
                failures.iter().any(|f| f.contains("isrc mismatch")),
                "'{title}' / '{file_album}' / {seconds}s: {failures:?}"
            );
        }
    }

    /// #831: la duración de The Temptations (5,4 s fuera de una tolerancia de
    /// 5,1 s) sigue rechazándose.
    #[test]
    fn a_duration_beyond_the_trimmed_tolerance_is_still_rejected() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("temptations.flac");
        write_flac_for_edition_case(
            &path,
            "My Girl",
            "The Temptations",
            "Meet",
            "USMO16400001",
            205,
        );
        let outcome = verify_delivery_snapshot(
            &path,
            &ExpectedDelivery {
                catalog_duration_ms: Some(199_600),
                ..edition_catalog("My Girl", "The Temptations", "Meet", "USMO16400001")
            },
            None,
            false,
            3.1,
            None,
        );
        let failures = rejected_failures(outcome);
        assert!(
            failures
                .iter()
                .any(|f| f.contains("duration out of tolerance")),
            "{failures:?}"
        );
    }

    /// «Burn (with Astrus*)»: 177.1 s en el catálogo (primer servicio que la
    /// importó) y 183 s en Qobuz, con el mismo ISRC. Manda lo que declara el
    /// ítem entregado; con otro ISRC, o si el fichero dura menos de lo
    /// declarado (truncado), sigue siendo un rechazo.
    #[test]
    fn the_delivered_item_vouches_for_its_own_duration() {
        const ISRC: &str = "QM6P42222839";
        let dir = tempfile::TempDir::new().unwrap();
        let gate = |file_secs: u64, item_isrc: &str, declared: Option<f64>| {
            let path = dir.path().join(format!("{file_secs}-{item_isrc}.flac"));
            write_flac_for_edition_case(
                &path,
                "Burn",
                "Call Me Karizma",
                "Francis",
                item_isrc,
                file_secs,
            );
            verify_delivery_snapshot(
                &path,
                &ExpectedDelivery {
                    catalog_duration_ms: Some(177_147),
                    ..edition_catalog("Burn", "Call Me Karizma", "Francis", ISRC)
                },
                Some(&DeliveredItemEvidence {
                    duration_secs: declared,
                    ..edition_item("Francis", item_isrc, ReleaseKind::Album)
                }),
                false,
                2.0,
                None,
            )
        };

        assert!(gate(182, ISRC, Some(183.0)).is_ok());
        // #939 (punto 3): otro ISRC con un fichero que dura lo que la API
        // declara es otra edición: sigue sin pasar, pero puede ir a Reviews.
        match gate(182, "QM6P42200000", Some(183.0)) {
            Err(DeliveryFailure::EditionVariant(failures)) => assert!(
                failures
                    .iter()
                    .any(|f| f.contains("duration out of tolerance"))
                    && failures.iter().any(|f| f.contains("isrc mismatch")),
                "{failures:?}"
            ),
            other => panic!("otra edición: se esperaba EditionVariant, obtuve {other:?}"),
        }
        // Sin duración declarada no hay prueba de que no sea un truncado, y un
        // avance de 30 s no dura lo que la API declara: rechazo sin revisión.
        for (secs, isrc, declared) in [(182, ISRC, None), (30, ISRC, Some(183.0))] {
            let failures = rejected_failures(gate(secs, isrc, declared));
            assert!(
                failures
                    .iter()
                    .any(|f| f.contains("duration out of tolerance")),
                "{secs}s / {isrc} / {declared:?}: {failures:?}"
            );
        }
    }

    // ---- #861: mismo ISRC, título o pista que el álbum explica ----

    const ALBUM_CASE_ISRC: &str = "GBAYE0000861";

    /// Gate con el mismo ISRC en catálogo, ítem y fichero, y álbumes y números
    /// de pista a elección. El ítem entregado lleva el álbum del fichero.
    fn gate_with_albums(
        file_title: &str,
        file_album: &str,
        catalog_title: &str,
        catalog_album: &str,
        tracks: (Option<&str>, Option<i64>),
    ) -> Result<VerifiedDelivery, DeliveryFailure> {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("case.flac");
        write_flac_for_edition_case(
            &path,
            file_title,
            "Verified Artist",
            file_album,
            ALBUM_CASE_ISRC,
            200,
        );
        if let Some(file_track) = tracks.0 {
            let mut tag = metaflac::Tag::read_from_path(&path).unwrap();
            tag.vorbis_comments_mut()
                .set("TRACKNUMBER", vec![file_track]);
            tag.write_to_path(&path).unwrap();
        }
        let expected = ExpectedDelivery {
            track_number: tracks.1,
            ..edition_catalog(
                catalog_title,
                "Verified Artist",
                catalog_album,
                ALBUM_CASE_ISRC,
            )
        };
        let item = edition_item(file_album, ALBUM_CASE_ISRC, ReleaseKind::Album);
        verify_delivery_snapshot(&path, &expected, Some(&item), false, 0.0, None)
    }

    fn assert_title_review(outcome: Result<VerifiedDelivery, DeliveryFailure>, case: &str) {
        match outcome {
            Err(DeliveryFailure::NeedsReview(evidence)) => assert!(
                evidence
                    .iter()
                    .any(|e| e.contains("same recording ISRC") && e.contains("title")),
                "{case}: {evidence:?}"
            ),
            other => panic!("{case}: debe ir a revisión por título: {other:?}"),
        }
    }

    /// #861: el sufijo del catálogo nombra el álbum que el fichero ya lleva.
    #[test]
    fn same_isrc_accepts_a_catalog_suffix_that_names_the_delivered_album() {
        assert_accepted(
            gate_with_albums(
                "Invented Song",
                "Live At The Venue",
                "Invented Song - Live At The Venue/1991",
                "Invented Song",
                (None, None),
            ),
            "sufijo con álbum y año",
        );
        assert_accepted(
            gate_with_albums(
                "Invented Song",
                "Live At The Venue",
                "Invented Song (Live At The Venue)",
                "Invented Song",
                (None, None),
            ),
            "sufijo entre paréntesis",
        );
    }

    /// #861: lo mismo a la inversa: el fichero lleva el sufijo y lo explica el
    /// álbum del catálogo.
    #[test]
    fn same_isrc_accepts_a_file_suffix_that_names_the_catalog_album() {
        assert_accepted(
            gate_with_albums(
                "Invented Song - Live At The Venue",
                "Some Compilation",
                "Invented Song",
                "Live At The Venue",
                (None, None),
            ),
            "sufijo del fichero explicado por el álbum del catálogo",
        );
    }

    /// #861: una variante que el álbum del otro lado no explica sigue en
    /// revisión, incluida la de estudio entregada desde un álbum «(Live)».
    #[test]
    fn same_isrc_keeps_review_when_the_other_albums_do_not_explain_the_variant() {
        // Bonus en directo de una edición deluxe: el álbum entregado es de
        // estudio y no nombra el concierto.
        assert_title_review(
            gate_with_albums(
                "Invented Song",
                "Studio Album (Deluxe Edition)",
                "Invented Song - Broadcast Session: Live at Somewhere",
                "Invented Song",
                (None, None),
            ),
            "bonus en directo sin álbum que lo explique",
        );
        // La variante «(Live)» del fichero la explica su propio álbum, no el
        // del catálogo (un sencillo de estudio).
        assert_title_review(
            gate_with_albums(
                "Invented Song (Live)",
                "Studio Album (Live)",
                "Invented Song",
                "Invented Song",
                (None, None),
            ),
            "estudio entregado desde un álbum en directo",
        );
        // Un álbum que no nombra la variante no la explica.
        assert_title_review(
            gate_with_albums(
                "Invented Song",
                "Another Album",
                "Invented Song - Live At The Venue/1991",
                "Invented Song",
                (None, None),
            ),
            "álbum entregado distinto del sufijo",
        );
    }

    /// #861: título bilingüe frente al latino solo, y numeración de parte.
    #[test]
    fn same_isrc_accepts_bilingual_titles_and_part_numbering() {
        let cases = [
            ("한글 Invented", "Invented"),
            ("Invented", "한글 Invented"),
            ("Invented (한글)", "Invented"),
            ("Invented Song Pt 1", "Invented Song"),
            ("Invented Song", "Invented Song Pt. 1"),
            ("Invented Song Part 1", "Invented Song Pt 1"),
            ("INVENTED SONG", "Invented Song Part II"),
        ];
        for (file_title, catalog_title) in cases {
            assert_accepted(
                gate_with_matching_isrc(
                    file_title,
                    "Verified Artist",
                    catalog_title,
                    "Verified Artist",
                ),
                &format!("'{file_title}' vs '{catalog_title}'"),
            );
        }
        // Un título solo en otra escritura, o un número que es todo el título,
        // no se reduce a nada que comparar.
        for (file_title, catalog_title) in [("한글", "Invented"), ("Part 1", "Part 2 Song")] {
            assert_title_review(
                gate_with_matching_isrc(
                    file_title,
                    "Verified Artist",
                    catalog_title,
                    "Verified Artist",
                ),
                &format!("'{file_title}' vs '{catalog_title}'"),
            );
        }
    }

    /// #861: sin ISRC acreditado, ninguna de estas concesiones se aplica.
    #[test]
    fn title_explained_by_the_album_needs_the_isrc() {
        let failures = rejected_failures(gate_without_isrc(
            "Invented Song",
            "Verified Artist",
            "Invented Song Pt 1",
            "Verified Artist",
        ));
        assert!(
            failures.iter().any(|f| f.contains("tag 'title' mismatch")),
            "{failures:?}"
        );
    }

    /// #861: solo cambia el número de pista, con el mismo ISRC y el mismo
    /// álbum: se acepta. Sin ISRC acreditado sigue siendo un fallo (lo cubre
    /// `tag_mismatch_and_format_tolerances`).
    #[test]
    fn same_isrc_and_album_accepts_a_different_track_number() {
        assert_accepted(
            gate_with_albums(
                "Invented Song",
                "Invented Album",
                "Invented Song",
                "Invented Album",
                (Some("9"), Some(3)),
            ),
            "mismo álbum, otra pista",
        );
        assert_accepted(
            gate_with_albums(
                "Invented Song",
                "invented album",
                "Invented Song",
                "Invented Album",
                (Some("14"), Some(3)),
            ),
            "mismo álbum con otras mayúsculas, otra pista",
        );
    }

    fn write_original_case(path: &Path, title: &str, album: &str, isrc: &str, track: &str) {
        write_flac_for_edition_case(path, title, "Arc", album, isrc, 200);
        let mut tag = metaflac::Tag::read_from_path(path).unwrap();
        tag.vorbis_comments_mut().set("TRACKNUMBER", vec![track]);
        tag.write_to_path(path).unwrap();
    }

    /// Fila de la compilación del catálogo: álbum, pista e ISRC propios.
    fn va_compilation_catalog() -> ExpectedDelivery {
        ExpectedDelivery {
            track_number: Some(13),
            ..edition_catalog("Backslide", "Arc", "Various Soundtrack", "USAT22400013")
        }
    }

    fn chosen_original(title: &str, isrc: &str) -> ChosenOriginal {
        ChosenOriginal {
            title: title.to_string(),
            album: "Original LP".to_string(),
            track_number: Some(6),
            isrc: Some(isrc.to_string()),
            artist: Some("Arc".to_string()),
            duration_secs: Some(200.0),
        }
    }

    /// #860: la pista de una compilación se bajó del álbum original (otro ISRC,
    /// otro álbum, otra posición). Contra la fila de la compilación se
    /// rechazaba siempre; contra el ítem elegido pasa.
    #[test]
    fn a_refined_original_is_verified_against_the_chosen_item() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("original.flac");
        write_original_case(&path, "Backslide", "Original LP", "USAT22400006", "6");
        let item = edition_item("Original LP", "USAT22400006", ReleaseKind::Album);

        let failures = rejected_failures(verify_delivery_snapshot(
            &path,
            &va_compilation_catalog(),
            Some(&item),
            false,
            0.0,
            None,
        ));
        assert!(
            failures.iter().any(|f| f.contains("isrc mismatch")),
            "sin refinar, el original es un ISRC distinto: {failures:?}"
        );

        let expected = expected_for_original_release(
            &va_compilation_catalog(),
            &chosen_original("Backslide", "USAT22400006"),
        );
        let outcome = verify_delivery_snapshot(&path, &expected, Some(&item), false, 0.0, None);
        assert!(
            outcome.is_ok(),
            "el original elegido debe pasar: {outcome:?}"
        );
    }

    /// #860: contra el ítem elegido sigue habiendo gate: un fichero con otro
    /// álbum, otra posición o otro ISRC que el ítem se rechaza.
    #[test]
    fn a_refined_original_still_fails_when_the_file_is_not_the_chosen_item() {
        let expected = expected_for_original_release(
            &va_compilation_catalog(),
            &chosen_original("Backslide", "USAT22400006"),
        );
        for (album, isrc, track, field) in [
            ("Various Soundtrack", "USAT22400006", "6", "album"),
            // Con ISRC y álbum iguales, el número de pista solo no rechaza (#861).
            ("Original LP", "USAT22400099", "6", "isrc"),
        ] {
            let dir = tempfile::TempDir::new().unwrap();
            let path = dir.path().join("wrong.flac");
            write_original_case(&path, "Backslide", album, isrc, track);
            let failures = rejected_failures(verify_delivery_snapshot(
                &path,
                &expected,
                Some(&edition_item(
                    "Original LP",
                    "USAT22400006",
                    ReleaseKind::Album,
                )),
                false,
                0.0,
                None,
            ));
            assert!(
                failures.iter().any(|f| f.contains(field)),
                "{field}: {failures:?}"
            );
        }
    }

    /// #881: con ISRC distinto, el título no basta: la duración conocida (±2 s)
    /// y el artista entregado deben corroborar la toma. Un ISRC igual sigue
    /// acreditando la grabación sin esas dos pruebas.
    #[test]
    fn a_different_isrc_needs_duration_and_artist_evidence() {
        let catalog = va_compilation_catalog();

        let mut wrong_artist = chosen_original("Backslide", "USAT22400006");
        wrong_artist.artist = Some("Some Other Artist".to_string());
        assert_eq!(
            expected_for_original_release(&catalog, &wrong_artist),
            catalog,
            "otro artista no acredita la grabación"
        );

        let mut unknown_duration = catalog.clone();
        unknown_duration.catalog_duration_ms = None;
        assert_eq!(
            expected_for_original_release(
                &unknown_duration,
                &chosen_original("Backslide", "USAT22400006")
            ),
            unknown_duration,
            "sin duración de catálogo no hay evidencia"
        );

        let mut zero_duration = catalog.clone();
        zero_duration.catalog_duration_ms = Some(0);
        assert_eq!(
            expected_for_original_release(
                &zero_duration,
                &chosen_original("Backslide", "USAT22400006")
            ),
            zero_duration,
            "una duración de catálogo 0 es desconocida"
        );

        let mut unknown_physical = chosen_original("Backslide", "USAT22400006");
        unknown_physical.duration_secs = None;
        assert_eq!(
            expected_for_original_release(&catalog, &unknown_physical),
            catalog,
            "sin duración física no hay evidencia"
        );

        let mut same_isrc = chosen_original("Backslide - Live", "USAT22400013");
        same_isrc.artist = None;
        same_isrc.duration_secs = None;
        let accepted = expected_for_original_release(&catalog, &same_isrc);
        assert_eq!(
            accepted.album.as_deref(),
            Some("Original LP"),
            "el mismo ISRC acredita la grabación"
        );
        assert_eq!(accepted.track_number, Some(6));
    }

    /// #860: la regla determinista no admite otra toma con ISRC distinto.
    #[test]
    fn a_refined_original_with_a_variant_title_keeps_the_catalog_expectation() {
        for title in [
            "Backslide - Live",
            "Backslide (Acoustic)",
            "Backslide - Remix",
            "Backslide (Mono)",
            "Backslide - Radio Edit",
            "Backslide (Demo)",
            "Backslide (Instrumental)",
        ] {
            let catalog = va_compilation_catalog();
            assert_eq!(
                expected_for_original_release(&catalog, &chosen_original(title, "USAT22400006")),
                catalog,
                "{title}"
            );
        }
        // Con ISRC igual la identidad ya está probada; la remasterización es
        // neutra para el título.
        let same_isrc = expected_for_original_release(
            &va_compilation_catalog(),
            &chosen_original("Backslide - Live", "usat-22-400013"),
        );
        assert_eq!(same_isrc.album.as_deref(), Some("Original LP"));
        let remaster = expected_for_original_release(
            &va_compilation_catalog(),
            &chosen_original("Backslide (2011 Remaster)", "USAT22400006"),
        );
        assert_eq!(remaster.track_number, Some(6));
    }

    // ---- #871: original del artista por cualquier ruta, ISRC regional y ruido de versión ----

    /// #871 (1): la fila del catálogo es de una compilación y el plan, venga de
    /// donde venga, entregó el álbum original del artista: otro ISRC, otro
    /// álbum, otra posición. La regla de #860 aplica sin pasar por el
    /// refinamiento.
    #[test]
    fn a_compilation_catalog_accepts_the_artists_original_by_any_route() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("original.flac");
        write_original_case(&path, "Backslide", "Original LP", "USAT22400006", "6");
        let item = edition_item("Original LP", "USAT22400006", ReleaseKind::Album);
        let expected = expected_for_compilation_catalog(
            &va_compilation_catalog(),
            &chosen_original("Backslide", "USAT22400006"),
        );
        let outcome = verify_delivery_snapshot(&path, &expected, Some(&item), false, 0.0, None);
        assert!(
            outcome.is_ok(),
            "el original entregado debe pasar: {outcome:?}"
        );
    }

    /// #871 (1): si el ítem entregado es del mismo álbum que el catálogo no hay
    /// otro lanzamiento que corroborar: álbum y pista del catálogo siguen siendo
    /// gate.
    #[test]
    fn a_compilation_catalog_keeps_its_checks_for_a_delivery_from_the_same_album() {
        let catalog = va_compilation_catalog();
        let same_album_delivery = ChosenOriginal {
            title: "Backslide".to_string(),
            album: "Various Soundtrack (Deluxe Edition)".to_string(),
            track_number: Some(13),
            isrc: Some("USAT22400013".to_string()),
            artist: Some("Arc".to_string()),
            duration_secs: Some(200.0),
        };
        assert_eq!(
            expected_for_compilation_catalog(&catalog, &same_album_delivery),
            catalog
        );
    }

    /// #871 (1): la identidad de la grabación sigue siendo gate: otra toma, otro
    /// título o una duración fuera de ±2 s no pasan aunque el álbum sea otro.
    #[test]
    fn a_compilation_catalog_still_rejects_another_take_or_duration() {
        for title in [
            "Backslide - Live",
            "Backslide (Acoustic)",
            "Backslide - Remix",
            "Backslide (Mono)",
            "Backslide - Radio Edit",
            "Backslide (Demo)",
            "Some Other Song",
        ] {
            let catalog = va_compilation_catalog();
            assert_eq!(
                expected_for_compilation_catalog(&catalog, &chosen_original(title, "USAT22400006")),
                catalog,
                "{title}"
            );
        }
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("long.flac");
        write_flac_for_edition_case(
            &path,
            "Backslide",
            "Arc",
            "Original LP",
            "USAT22400006",
            207,
        );
        let expected = expected_for_compilation_catalog(
            &va_compilation_catalog(),
            &chosen_original("Backslide", "USAT22400006"),
        );
        let failures = rejected_failures(verify_delivery_snapshot(
            &path,
            &expected,
            Some(&edition_item(
                "Original LP",
                "USAT22400006",
                ReleaseKind::Album,
            )),
            false,
            0.0,
            None,
        ));
        assert!(
            failures
                .iter()
                .any(|f| f.contains("duration out of tolerance")),
            "{failures:?}"
        );
    }

    /// Entrega con el ISRC regional del ítem (`GB…`) frente al del catálogo
    /// (`US…`), con álbum, pista y duración a elección.
    fn regional_isrc_gate(
        file_title: &str,
        file_album: &str,
        file_track: &str,
        seconds: u64,
    ) -> Result<VerifiedDelivery, DeliveryFailure> {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("regional.flac");
        write_original_case(&path, file_title, file_album, "GBAYE0000871", file_track);
        if seconds != 200 {
            write_flac_for_edition_case(
                &path,
                file_title,
                "Arc",
                file_album,
                "GBAYE0000871",
                seconds,
            );
            let mut tag = metaflac::Tag::read_from_path(&path).unwrap();
            tag.vorbis_comments_mut()
                .set("TRACKNUMBER", vec![file_track]);
            tag.write_to_path(&path).unwrap();
        }
        let expected = ExpectedDelivery {
            track_number: Some(5),
            ..edition_catalog("Invented Song", "Arc", "Invented Album", "USAT22400871")
        };
        let item = edition_item(file_album, "GBAYE0000871", ReleaseKind::Album);
        verify_delivery_snapshot(&path, &expected, Some(&item), false, 0.0, None)
    }

    /// #871 (2): mismo título, artista, álbum (normalizado), pista y duración con
    /// un ISRC regional distinto es la misma grabación.
    #[test]
    fn a_regional_isrc_is_accepted_when_title_album_track_and_duration_agree() {
        for album in [
            "Invented Album",
            "invented album",
            "Invented Album (Deluxe Edition)",
        ] {
            assert_accepted(regional_isrc_gate("Invented Song", album, "5", 200), album);
        }
        assert_accepted(
            regional_isrc_gate("Invented Song", "Invented Album", "5", 201),
            "duración a 1 s",
        );
    }

    /// #871 (2): quitar cualquiera de las evidencias deja el rechazo de hoy.
    #[test]
    fn a_regional_isrc_is_still_rejected_without_the_full_evidence() {
        for (title, album, track, seconds, case) in [
            ("Invented Song", "Another Album", "5", 200, "otro álbum"),
            ("Invented Song", "Invented Album", "7", 200, "otra pista"),
            ("Invented Song", "Invented Album", "5", 207, "otra duración"),
            ("Another Song", "Invented Album", "5", 200, "otro título"),
            (
                "Invented Song - Live",
                "Invented Album",
                "5",
                200,
                "otra toma",
            ),
        ] {
            let failures = rejected_failures(regional_isrc_gate(title, album, track, seconds));
            assert!(
                failures.iter().any(|f| f.contains("isrc mismatch")),
                "{case}: {failures:?}"
            );
        }
    }

    /// #871 (2): el álbum se normaliza también en la puntuación.
    #[test]
    fn album_names_differing_only_in_punctuation_are_the_same_album() {
        assert!(same_album(
            "Invented Album: The Story",
            "Invented Album - The Story"
        ));
        assert!(same_album("Rock 'n' Roll", "Rock n Roll"));
        assert!(!same_album("Invented Album", "Another Album"));
    }

    /// #871 (3): con el mismo ISRC, el ruido de máster y de versión, la
    /// puntuación y los espacios no cambian la grabación.
    #[test]
    fn same_isrc_accepts_version_noise_punctuation_and_spacing() {
        let cases = [
            (
                "Invented Song (Mono LP Version)",
                "Invented Album",
                "Invented Song (2008 Remastered Original Mono LP Version)",
                "Invented Album",
            ),
            (
                "Don't...Stop",
                "Invented Album",
                "Dont ... Stop - 2011 Remastered Version",
                "Invented Album",
            ),
            (
                "One, Two, Three",
                "The Mono Album",
                "One Two Three - The Mono Album",
                "The Mono Album",
            ),
            (
                "Invented  Song",
                "Invented Album",
                "Invented Song  (Remastered 2009)",
                "Invented Album",
            ),
            (
                "Invented Song",
                "Live At The Venue",
                "Invented Song - Live At The Venue/1991",
                "Invented Song",
            ),
        ];
        for (file_title, file_album, catalog_title, catalog_album) in cases {
            assert_accepted(
                gate_with_albums(
                    file_title,
                    file_album,
                    catalog_title,
                    catalog_album,
                    (None, None),
                ),
                &format!("'{file_title}' vs '{catalog_title}'"),
            );
        }
    }

    /// #871 (3): una toma distinta sigue yendo a revisión aunque el ISRC sea el
    /// mismo, y sin ISRC el ruido de versión no acredita nada.
    #[test]
    fn same_isrc_still_reviews_another_take_and_noise_needs_the_isrc() {
        for file_title in [
            "Invented Song (Rerecorded)",
            "Invented Song - Remix",
            "Invented Song (Acoustic)",
            "Invented Song - Demo",
            "Invented Song (Radio Edit)",
            "Invented Song - Live At Nowhere",
        ] {
            assert_title_review(
                gate_with_albums(
                    file_title,
                    "Invented Album",
                    "Invented Song (2008 Remastered Version)",
                    "Invented Album",
                    (None, None),
                ),
                file_title,
            );
        }
        let failures = rejected_failures(gate_without_isrc(
            "Don't...Stop",
            "Verified Artist",
            "Dont ... Stop - 2011 Remastered Version",
            "Verified Artist",
        ));
        assert!(
            failures.iter().any(|f| f.contains("tag 'title' mismatch")),
            "{failures:?}"
        );
    }

    // ---- #939 (punto 3): otra edición frente a un fichero malo ----

    fn untrimmed(file_secs: f64) -> Option<DeliveredDuration> {
        Some(DeliveredDuration {
            file_secs,
            trimmed_secs: 0.0,
        })
    }

    fn item_lasting(declared: Option<f64>) -> DeliveredItemEvidence {
        DeliveredItemEvidence {
            isrc: Some("USEP41429017".to_string()),
            album: None,
            release_kind: ReleaseKind::Album,
            duration_secs: declared,
        }
    }

    #[test]
    fn only_isrc_and_duration_against_the_catalog_make_an_edition_variant() {
        let isrc =
            "isrc mismatch: delivered item 'USEP41429017' vs catalog 'USEP41429003'".to_string();
        let duration =
            "duration out of tolerance: physical 181.8s vs catalog 177.1s (allowed ±4.0s)"
                .to_string();
        let item = item_lasting(Some(181.0));
        assert!(is_edition_variant(
            std::slice::from_ref(&isrc),
            Some(&item),
            untrimmed(181.8)
        ));
        assert!(is_edition_variant(
            &[isrc.clone(), duration.clone()],
            Some(&item),
            untrimmed(181.8)
        ));
        assert!(is_edition_variant(
            std::slice::from_ref(&duration),
            Some(&item),
            untrimmed(181.8)
        ));
        // La edición deluxe pone la pista en otra posición.
        let track = "track number mismatch: file Some(14) vs catalog 9".to_string();
        assert!(is_edition_variant(
            &[isrc.clone(), track.clone()],
            Some(&item),
            untrimmed(181.8)
        ));
        // Otra posición sola no es prueba de edición.
        assert!(!is_edition_variant(&[track], Some(&item), untrimmed(181.8)));

        // Un título distinto, una portada que falta o el ISRC del fichero contra
        // el del ítem no son de edición: rechazo sin revisión.
        for other in [
            "tag 'title' mismatch: file 'Better With You' vs catalog 'Sex E Bizarre'",
            "cover art missing or invalid in the delivered file",
            "tag 'isrc' mismatch: file 'A' vs delivered item 'B'",
        ] {
            assert!(!is_edition_variant(
                &[isrc.clone(), other.to_string()],
                Some(&item),
                untrimmed(181.8)
            ));
        }
        // Un truncado o un avance no dura lo que la API declara.
        assert!(!is_edition_variant(
            std::slice::from_ref(&duration),
            Some(&item),
            untrimmed(30.0)
        ));
        // Sin duración declarada, sin ítem o sin medida física, no hay prueba.
        assert!(!is_edition_variant(
            std::slice::from_ref(&duration),
            Some(&item_lasting(None)),
            untrimmed(181.8)
        ));
        assert!(!is_edition_variant(
            std::slice::from_ref(&duration),
            None,
            untrimmed(181.8)
        ));
        assert!(!is_edition_variant(&[duration], Some(&item), None));
        assert!(!is_edition_variant(&[], Some(&item), untrimmed(181.8)));
    }

    // ---- Falsos rechazos: silencio recortado, empaquetado del álbum, tipografía ----

    /// Una entrega inventada frente a su fila de catálogo («Invented Song», Arc,
    /// «Invented Album», pista 5, 200 s, ISRC [`CATALOG_ISRC`]).
    struct Case<'a> {
        title: &'a str,
        artist: &'a str,
        album: &'a str,
        track: &'a str,
        isrc: &'a str,
        file_secs: u64,
        trimmed_secs: f64,
        declared_secs: Option<f64>,
        kind: ReleaseKind,
    }

    const CATALOG_ISRC: &str = "USAT22400871";
    const OTHER_ISRC: &str = "GBAYE0000871";

    impl Default for Case<'_> {
        fn default() -> Self {
            Case {
                title: "Invented Song",
                artist: "Arc",
                album: "Invented Album",
                track: "5",
                isrc: OTHER_ISRC,
                file_secs: 200,
                trimmed_secs: 0.0,
                declared_secs: None,
                kind: ReleaseKind::Album,
            }
        }
    }

    fn invented_catalog() -> ExpectedDelivery {
        ExpectedDelivery {
            track_number: Some(5),
            ..edition_catalog("Invented Song", "Arc", "Invented Album", CATALOG_ISRC)
        }
    }

    fn run_case(
        case: &Case<'_>,
        expected: &ExpectedDelivery,
    ) -> Result<VerifiedDelivery, DeliveryFailure> {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("case.flac");
        write_flac_for_edition_case(
            &path,
            case.title,
            case.artist,
            case.album,
            case.isrc,
            case.file_secs,
        );
        let mut tag = metaflac::Tag::read_from_path(&path).unwrap();
        tag.vorbis_comments_mut()
            .set("TRACKNUMBER", vec![case.track]);
        tag.write_to_path(&path).unwrap();
        let item = DeliveredItemEvidence {
            duration_secs: case.declared_secs,
            ..edition_item(case.album, case.isrc, case.kind)
        };
        verify_delivery_snapshot(&path, expected, Some(&item), false, case.trimmed_secs, None)
    }

    /// El recorte acorta el fichero, no la grabación: la misma pista en otra
    /// edición del mismo álbum se reconoce por lo que duraba al llegar.
    #[test]
    fn trimmed_silence_does_not_turn_the_same_recording_into_another_edition() {
        for (file_secs, trimmed_secs) in [(197, 3.0), (167, 33.0)] {
            let case = Case {
                file_secs,
                trimmed_secs,
                ..Case::default()
            };
            assert_accepted(
                run_case(&case, &invented_catalog()),
                &format!("{file_secs}s + {trimmed_secs}s recortados"),
            );
        }
        // El catálogo ya venía sin ese silencio: vale el fichero recortado.
        let case = Case {
            trimmed_secs: 12.0,
            ..Case::default()
        };
        assert_accepted(
            run_case(&case, &invented_catalog()),
            "catálogo sin silencio",
        );
    }

    /// El recorte se descuenta exacto: una duración distinta de verdad se rechaza
    /// aunque la diferencia quepa en lo recortado, también con el mismo ISRC.
    #[test]
    fn trimmed_silence_does_not_widen_the_duration_tolerance() {
        for isrc in [OTHER_ISRC, CATALOG_ISRC] {
            for (file_secs, trimmed_secs) in [(180, 33.0), (220, 33.0), (180, 12.0)] {
                let case = Case {
                    isrc,
                    file_secs,
                    trimmed_secs,
                    ..Case::default()
                };
                let failures = rejected_failures(run_case(&case, &invented_catalog()));
                assert!(
                    failures
                        .iter()
                        .any(|f| f.contains("duration out of tolerance")),
                    "{isrc} {file_secs}s + {trimmed_secs}s: {failures:?}"
                );
            }
        }
    }

    /// La API declara la duración del fichero que manda: se compara con la
    /// entregada, no con la recortada.
    #[test]
    fn the_declared_duration_is_compared_before_the_trim() {
        let case = |file_secs, declared| Case {
            isrc: CATALOG_ISRC,
            file_secs,
            trimmed_secs: 20.0,
            declared_secs: Some(declared),
            ..Case::default()
        };
        assert_accepted(
            run_case(&case(188, 208.0), &invented_catalog()),
            "dura lo declarado antes del recorte",
        );
        rejected_failures(run_case(&case(188, 188.0), &invented_catalog()));
    }

    /// Mismo ISRC, título y álbum, y un fichero entero, pero dura mucho más o
    /// menos que la pista pedida: puede ser otra versión. No se acepta.
    #[test]
    fn a_large_duration_gap_needs_review_even_with_the_same_isrc() {
        let gate = |catalog_secs: i64, file_secs: u64, trimmed_secs: f64| {
            let case = Case {
                isrc: CATALOG_ISRC,
                file_secs,
                trimmed_secs,
                declared_secs: Some(file_secs as f64 + trimmed_secs),
                ..Case::default()
            };
            let expected = ExpectedDelivery {
                catalog_duration_ms: Some(catalog_secs * 1000),
                ..invented_catalog()
            };
            run_case(&case, &expected)
        };

        for (catalog_secs, file_secs, trimmed_secs) in [
            (200, 351, 0.0),
            (200, 77, 0.0),
            (200, 211, 0.0),
            // El recorte no esconde la diferencia de lo entregado.
            (200, 209, 10.0),
            // En una pista corta 7 s ya son otro montaje.
            (38, 45, 0.0),
        ] {
            match gate(catalog_secs, file_secs, trimmed_secs) {
                Err(DeliveryFailure::NeedsReview(evidence)) => assert!(
                    evidence.join("; ").contains("duration needs manual review"),
                    "{evidence:?}"
                ),
                other => panic!(
                    "{catalog_secs}s pedidos, {file_secs}s + {trimmed_secs}s entregados: {other:?}"
                ),
            }
        }

        // Máster o silencio de más: la misma grabación en otro servicio.
        for (catalog_secs, file_secs, trimmed_secs) in [
            (200, 209, 0.0),
            (200, 191, 0.0),
            (38, 41, 0.0),
            (200, 200, 15.0),
        ] {
            assert_accepted(
                gate(catalog_secs, file_secs, trimmed_secs),
                &format!("{catalog_secs}s frente a {file_secs}s + {trimmed_secs}s"),
            );
        }
    }

    /// Un sufijo que dice cómo se empaqueta o vende el álbum, o el crédito de una
    /// banda sonora, no lo convierte en otra recopilación.
    #[test]
    fn packaging_and_soundtrack_suffixes_name_the_same_album() {
        for (delivered, catalog) in [
            ("Arcade", "Arcade (Double Disc Version)"),
            ("Arcade (U.S. Release)", "Arcade"),
            ("Arcade - UK Edition", "Arcade [US Edition]"),
            ("Arcade (Limited Collector’s Edition)", "Arcade"),
            ("Arcade (The Album)", "Arcade"),
            ("Arcade", "Arcade: The Album"),
            ("Arcade", "Arcade (Bonus Track Version)"),
            (
                "Arcade (Music from and Inspired by the Invented Studio Film)",
                "Arcade",
            ),
            (
                "Arcade (Music from & Inspired by the Motion Picture)",
                "Arcade (Original Motion Picture Soundtrack)",
            ),
            (
                "Arcade (The Original Movie Soundtrack Deluxe Edition)",
                "Arcade (Original Movie Soundtrack)",
            ),
            ("Arcade (Original Sndtrk)", "Arcade (Original Soundtrack)"),
            ("Arcade Original Sndtrk", "Arcade Original Soundtrack"),
            (
                "Arcade: Original Motion Picture Soundtrack",
                "Arcade (Original Motion Picture Sndtrk)",
            ),
        ] {
            for (delivered, catalog) in [(delivered, catalog), (catalog, delivered)] {
                let case = Case {
                    album: delivered,
                    isrc: CATALOG_ISRC,
                    kind: ReleaseKind::Compilation,
                    ..Case::default()
                };
                let expected = ExpectedDelivery {
                    album: Some(catalog.to_string()),
                    ..invented_catalog()
                };
                assert_accepted(
                    run_case(&case, &expected),
                    &format!("'{delivered}' vs '{catalog}'"),
                );
            }
        }
    }

    /// Un sufijo que nombra otro disco, otro volumen, otra toma u otra obra sigue
    /// separando los álbumes: la recopilación va a revisión.
    #[test]
    fn suffixes_that_name_another_album_are_not_packaging() {
        for suffix in [
            "(Live Album)",
            "(The Remix Album)",
            "(Acoustic Version)",
            "(Instrumental Version)",
            "(Karaoke Version)",
            "(Mono Version)",
            "(Japanese Version)",
            "(Artist's Version)",
            "(Bonus Disc)",
            "(Disc 2)",
            "(Vol. 2)",
            "(The Singles)",
            "(Original Score)",
            "(Original Motion Picture Score)",
            "(Original Soundtrack Vol. 2)",
            "(Original Soundtrack 2)",
            "(Original Broadway Cast Recording)",
            "(Music from the Second Season Series)",
            "(Music from the Live Film)",
            "(Songs Inspired by the Film)",
        ] {
            let album = format!("Arcade {suffix}");
            let case = Case {
                album: &album,
                isrc: CATALOG_ISRC,
                kind: ReleaseKind::Compilation,
                ..Case::default()
            };
            let expected = ExpectedDelivery {
                album: Some("Arcade".to_string()),
                ..invented_catalog()
            };
            match run_case(&case, &expected) {
                Err(DeliveryFailure::NeedsReview(evidence)) => assert!(
                    evidence.join("; ").contains("delivered compilation"),
                    "'{album}': {evidence:?}"
                ),
                other => panic!("'{album}' debe ir a revisión: {other:?}"),
            }
        }
    }

    /// El empaquetado se lee solo en el álbum: en el título de la pista ese mismo
    /// texto puede nombrar otra versión.
    #[test]
    fn packaging_words_do_not_loosen_the_track_title() {
        for title in [
            "Invented Song (U.S. Release)",
            "Invented Song (The Album Version)",
            "Invented Song (Double Version)",
            "Invented Song (Original Soundtrack)",
        ] {
            let failures = rejected_failures(run_case(
                &Case {
                    title,
                    ..Case::default()
                },
                &invented_catalog(),
            ));
            assert!(
                failures.iter().any(|f| f.starts_with("tag 'title'")),
                "'{title}': {failures:?}"
            );
        }
    }

    /// Cada servicio escribe el mismo signo a su manera: apóstrofo, comillas,
    /// guion, elipsis y espacios no cambian de quién ni qué pista es.
    #[test]
    fn typographic_variants_are_the_same_text() {
        for (delivered, catalog) in [
            ("I\u{2019}m Away", "I'm Away"),
            ("I\u{2018}m Away", "I\u{02BC}m Away"),
            ("Say \u{201C}Yes\u{201D}", "Say \"Yes\""),
            ("Say \u{00AB}Yes\u{00BB}", "Say \u{201E}Yes\u{201C}"),
            ("Re\u{2010}entry", "Re-entry"),
            ("Re\u{2011}entry", "Re-entry"),
            ("1994\u{2013}2009", "1994-2009"),
            ("Wait\u{2026} What", "Wait... What"),
            ("So\u{00A0}Far\u{2009}Away", "So Far Away"),
            ("So\u{200B} Far Away", "So Far Away"),
        ] {
            for (delivered, catalog) in [(delivered, catalog), (catalog, delivered)] {
                let case = Case {
                    title: delivered,
                    artist: delivered,
                    album: delivered,
                    ..Case::default()
                };
                let expected = ExpectedDelivery {
                    title: catalog.to_string(),
                    artist: catalog.to_string(),
                    album: Some(catalog.to_string()),
                    ..invented_catalog()
                };
                assert_accepted(
                    run_case(&case, &expected),
                    &format!("'{delivered}' vs '{catalog}'"),
                );
            }
        }
        // Las reglas del título (apoyo de la versión, prefijo de rol) ven los
        // mismos signos.
        for (delivered, catalog) in [
            ("Away\u{2014}Remix", "Away (Remix)"),
            ("Away \u{2015} 2009 Remaster", "Away"),
            ("Chopin: I\u{2019}m Away", "I'm Away"),
        ] {
            assert!(
                titles_match(delivered, catalog),
                "'{delivered}' vs '{catalog}'"
            );
            assert!(
                titles_match(catalog, delivered),
                "'{catalog}' vs '{delivered}'"
            );
        }
    }

    /// Las tres reglas juntas no dejan pasar otra grabación.
    #[test]
    fn a_wrong_recording_is_still_rejected_with_every_new_allowance() {
        let expected = ExpectedDelivery {
            title: "I'm Away".to_string(),
            album: Some("Arcade (Double Disc Version)".to_string()),
            ..invented_catalog()
        };
        let same = || Case {
            title: "I\u{2019}m Away",
            album: "Arcade",
            file_secs: 190,
            trimmed_secs: 10.0,
            ..Case::default()
        };
        assert_accepted(run_case(&same(), &expected), "la grabación pedida");

        for (what, case) in [
            (
                "en vivo frente a estudio",
                Case {
                    title: "I\u{2019}m Away (Live)",
                    ..same()
                },
            ),
            (
                "duración distinta",
                Case {
                    file_secs: 180,
                    ..same()
                },
            ),
            (
                "otro artista",
                Case {
                    artist: "Bow",
                    ..same()
                },
            ),
            (
                "otra posición",
                Case {
                    track: "9",
                    ..same()
                },
            ),
            (
                "ISRC, álbum y pista distintos",
                Case {
                    album: "Greatest Hits",
                    track: "9",
                    ..same()
                },
            ),
        ] {
            let failures = rejected_failures(run_case(&case, &expected));
            assert!(
                failures.iter().any(|f| f.contains("isrc mismatch")),
                "{what}: {failures:?}"
            );
        }

        // Un remix que reutiliza el ISRC del original no se acepta: a revisión.
        for title in ["I\u{2019}m Away - Dub Remix", "I\u{2019}m Away (Live)"] {
            let case = Case {
                title,
                isrc: CATALOG_ISRC,
                ..same()
            };
            assert!(
                matches!(
                    run_case(&case, &expected),
                    Err(DeliveryFailure::NeedsReview(_))
                ),
                "'{title}' con el mismo ISRC debe ir a revisión"
            );
        }
    }
}
