//! Créditos por rol listos para etiquetas estándar (#851).
//!
//! Los proveedores sirven los créditos como una cadena ("Nombre, Producer,
//! MixingEngineer - Nombre, Composer"). [`parse_credits_string`] ya la trocea
//! por persona y rol; este módulo reparte cada rol en la etiqueta Vorbis que
//! entienden Picard, foobar2000 y Symfonium (`PRODUCER`, `MIXER`, `ENGINEER`,
//! `LYRICIST`, `COMPOSER`, `ARRANGER`, `CONDUCTOR`, `REMIXER`) y deja los
//! instrumentos y voces como `PERFORMER=Nombre (instrumento)`.
//!
//! Es puro: no lee ni escribe ficheros. El escritor FLAC y el de MP4 comparten
//! este reparto para que no diverjan.

use crate::metadata::parse_credits_string;

/// Claves Vorbis que este módulo reparte. El escritor FLAC las trata como
/// gestionadas: un re-etiquetado las sustituye en bloque.
pub const CREDIT_VORBIS_KEYS: &[&str] = &[
    "COMPOSER",
    "LYRICIST",
    "PRODUCER",
    "MIXER",
    "ENGINEER",
    "ARRANGER",
    "CONDUCTOR",
    "REMIXER",
    "PERFORMER",
];

/// Roles que nombran al artista o su papel genérico: ya viajan en `ARTIST`
/// y no son un instrumento, así que no generan `PERFORMER`.
const GENERIC_ROLES: &[&str] = &[
    "mainartist",
    "primaryartist",
    "featuredartist",
    "featuring",
    "artist",
    "associatedperformer",
    "performer",
    "performers",
    "studiopersonnel",
    "unknown",
    "other",
];

/// Roles que no son una interpretación ni un crédito de autoría o producción.
const NON_PERFORMER_ROLES: &[&str] = &[
    "publisher",
    "label",
    "labelmanager",
    "a&r",
    "ar",
    "manager",
    "distributor",
    "copyright",
    "photographer",
    "artworkdesigner",
    "designer",
    "linernotes",
    "liner",
    "notes",
    "recordlabel",
];

/// Rol de negocio (editorial, sello, representante…): no toca ni canta, así que
/// no es un intérprete. Los proveedores califican el de editorial («Music
/// Publisher», «Original Publisher»), por eso no basta la igualdad.
fn is_business_role(key: &str) -> bool {
    NON_PERFORMER_ROLES.contains(&key) || key.contains("publisher")
}

/// Créditos de una pista repartidos por etiqueta.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CreditTags {
    pub composer: Vec<String>,
    pub lyricist: Vec<String>,
    pub producer: Vec<String>,
    pub mixer: Vec<String>,
    pub engineer: Vec<String>,
    pub arranger: Vec<String>,
    pub conductor: Vec<String>,
    pub remixer: Vec<String>,
    /// `Nombre (instrumento)`.
    pub performer: Vec<String>,
}

impl CreditTags {
    /// `true` cuando ninguna etiqueta recibió valores.
    pub fn is_empty(&self) -> bool {
        self.entries().iter().all(|(_, values)| values.is_empty())
    }

    /// Pares clave Vorbis → valores, en el orden de [`CREDIT_VORBIS_KEYS`].
    pub fn entries(&self) -> [(&'static str, &Vec<String>); 9] {
        [
            ("COMPOSER", &self.composer),
            ("LYRICIST", &self.lyricist),
            ("PRODUCER", &self.producer),
            ("MIXER", &self.mixer),
            ("ENGINEER", &self.engineer),
            ("ARRANGER", &self.arranger),
            ("CONDUCTOR", &self.conductor),
            ("REMIXER", &self.remixer),
            ("PERFORMER", &self.performer),
        ]
    }

    fn push_unique(list: &mut Vec<String>, value: &str) {
        if !list.iter().any(|v| v.eq_ignore_ascii_case(value)) {
            list.push(value.to_string());
        }
    }
}

/// Reduce un rol a su forma comparable: minúsculas sin espacios, guiones ni
/// guiones bajos ("Mixing Engineer", "mixing-engineer" y "MixingEngineer"
/// coinciden).
fn normalize_role(role: &str) -> String {
    role.chars()
        .filter(|c| !c.is_whitespace() && !matches!(*c, '-' | '_' | '.'))
        .flat_map(char::to_lowercase)
        .collect()
}

/// Nombre legible de un instrumento: "BackgroundVocals" → "background vocals".
fn instrument_label(role: &str) -> String {
    let mut out = String::with_capacity(role.len() + 2);
    let mut prev_lower = false;
    for c in role.trim().chars() {
        if matches!(c, '_' | '-') {
            out.push(' ');
            prev_lower = false;
            continue;
        }
        if c.is_uppercase() && prev_lower {
            out.push(' ');
        }
        prev_lower = c.is_lowercase();
        out.extend(c.to_lowercase());
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Reparte un crédito (nombre + un rol) en `tags`.
fn add_credit(tags: &mut CreditTags, name: &str, role: &str) {
    let key = normalize_role(role);
    if key.is_empty() {
        return;
    }

    // Los roles compuestos de Qobuz ("ComposerLyricist") valen por dos.
    let mut matched = false;
    if key == "composerlyricist" || key == "lyricistcomposer" {
        CreditTags::push_unique(&mut tags.composer, name);
        CreditTags::push_unique(&mut tags.lyricist, name);
        return;
    }
    // Tidal llama «Songwriter» o «Writer» a la autoría de la composición.
    if key.contains("composer") || key == "songwriter" || key == "writer" {
        CreditTags::push_unique(&mut tags.composer, name);
        matched = true;
    } else if key.contains("lyricist") || key == "lyrics" || key == "lyricsby" {
        CreditTags::push_unique(&mut tags.lyricist, name);
        matched = true;
    } else if key.contains("remixer") {
        CreditTags::push_unique(&mut tags.remixer, name);
        matched = true;
    } else if key.contains("conductor") {
        CreditTags::push_unique(&mut tags.conductor, name);
        matched = true;
    } else if key.contains("arranger") || key.contains("orchestrator") {
        CreditTags::push_unique(&mut tags.arranger, name);
        matched = true;
    } else if key.contains("producer") {
        CreditTags::push_unique(&mut tags.producer, name);
        matched = true;
    } else if key == "mixer" || key.starts_with("mixing") || key.starts_with("mixed") {
        CreditTags::push_unique(&mut tags.mixer, name);
        matched = true;
    } else if key.contains("engineer")
        || key.starts_with("mastering")
        || key == "mastered"
        || key == "masterer"
    {
        CreditTags::push_unique(&mut tags.engineer, name);
        matched = true;
    }
    if matched {
        return;
    }

    if GENERIC_ROLES.contains(&key.as_str()) || is_business_role(&key) {
        return;
    }
    let instrument = instrument_label(role);
    if instrument.is_empty() {
        return;
    }
    CreditTags::push_unique(&mut tags.performer, &format!("{name} ({instrument})"));
}

/// Reparte una cadena de créditos del proveedor en etiquetas por rol.
///
/// `raw` es la cadena tal cual la sirve Qobuz (o cualquier forma que
/// [`parse_credits_string`] entienda). Un rol genérico ("MainArtist",
/// "performer") no genera etiqueta: el artista ya va en `ARTIST`.
pub fn credit_tags_from_string(raw: &str) -> CreditTags {
    let mut tags = CreditTags::default();
    for (name, roles) in parse_credits_string(raw, "performer") {
        for role in roles.split(',') {
            add_credit(&mut tags, &name, role);
        }
    }

    // Una lista plana ("Nombre, Soloist") no distingue personas de roles con
    // fiabilidad: sin un rol de autoría o producción ni el separador " - " de
    // Qobuz, se deja pasar para que se escriba tal cual.
    let only_performers = tags
        .entries()
        .iter()
        .all(|(key, values)| *key == "PERFORMER" || values.is_empty());
    if only_performers && !raw.contains(" - ") {
        tags.performer.clear();
    }
    tags
}

/// La cadena «Nombre, Rol - Nombre, Rol» sin las personas o entidades cuyo único
/// papel es de negocio. El escritor la usa cuando no hay ningún crédito que
/// repartir y guarda la cadena entera: sin esto, la editorial acabaría igual en
/// `PERFORMER`. Una cadena sin esos roles se devuelve intacta.
pub fn credits_without_business_roles(raw: &str) -> String {
    let segments: Vec<&str> = raw.split(" - ").collect();
    let kept: Vec<&str> = segments
        .iter()
        .copied()
        .filter(|segment| {
            let mut fields = segment.split(',').map(str::trim).filter(|f| !f.is_empty());
            fields.next();
            let mut roles = fields.map(normalize_role).peekable();
            roles.peek().is_none() || !roles.all(|role| is_business_role(&role))
        })
        .collect();
    if kept.len() == segments.len() {
        raw.to_string()
    } else {
        kept.join(" - ")
    }
}

/// Compositores del reparto, unidos para el campo `COMPOSER`/`©wrt`. `None`
/// si los créditos no nombran ninguno.
///
/// El escritor no emite `COMPOSER` desde los créditos (lo gobierna
/// `write_work_composer` sobre el compositor del proveedor), así que el
/// llamador lo usa como respaldo cuando el proveedor no dio compositor.
pub fn composer_from_credit_string(raw: &str) -> Option<String> {
    let composers = credit_tags_from_string(raw).composer;
    if composers.is_empty() {
        None
    } else {
        Some(composers.join("; "))
    }
}

/// Nombre apto para la cadena «Nombre, Rol - Nombre, Rol»: la coma y el
/// separador ` - ` del propio nombre no deben partir la lista.
fn credit_name_for_list(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(" - ", " \u{2013} ")
        // Marca que `parse_credits_string` devuelve a ", " (Earth, Wind & Fire).
        .replace(", ", "__COMMA_SPACE__")
        .replace(',', "__COMMA_SPACE__")
}

/// Rol apto para la lista: sin comas ni separadores.
fn credit_role_for_list(role: &str) -> String {
    role.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(" - ", " ")
        .replace(',', "/")
}

/// Forma la cadena de créditos de una pista desde la respuesta de Tidal
/// (`GET /v1/tracks/{id}/credits`): una lista de
/// `{"type": "Producer", "contributors": [{"name": "…"}]}`, desnuda o dentro
/// de `{"items": [...]}`.
///
/// El resultado usa el formato de Qobuz (`Nombre, Rol, Rol - Nombre, Rol`),
/// que [`credit_tags_from_string`] ya reparte, de modo que el escritor FLAC y
/// el de M4A comparten el reparto. Una persona con varios roles sale una sola
/// vez. Cadena vacía si la respuesta no trae ningún crédito.
pub fn credit_string_from_tidal_json(response: &serde_json::Value) -> String {
    let groups = match response {
        serde_json::Value::Array(groups) => groups.as_slice(),
        serde_json::Value::Object(map) => match map.get("items") {
            Some(serde_json::Value::Array(groups)) => groups.as_slice(),
            _ => return String::new(),
        },
        _ => return String::new(),
    };

    let mut people: Vec<(String, Vec<String>)> = Vec::new();
    for group in groups {
        let Some(role) = group
            .get("type")
            .and_then(serde_json::Value::as_str)
            .map(credit_role_for_list)
            .filter(|role| !role.is_empty())
        else {
            continue;
        };
        let Some(contributors) = group
            .get("contributors")
            .and_then(serde_json::Value::as_array)
        else {
            continue;
        };
        for contributor in contributors {
            let Some(name) = contributor
                .get("name")
                .and_then(serde_json::Value::as_str)
                .map(credit_name_for_list)
                .filter(|name| !name.is_empty())
            else {
                continue;
            };
            match people
                .iter_mut()
                .find(|(known, _)| known.eq_ignore_ascii_case(&name))
            {
                Some((_, roles)) => {
                    if !roles.iter().any(|r| r.eq_ignore_ascii_case(&role)) {
                        roles.push(role.clone());
                    }
                }
                None => people.push((name, vec![role.clone()])),
            }
        }
    }

    let mut segments: Vec<String> = people
        .iter()
        .map(|(name, roles)| format!("{name}, {}", roles.join(", ")))
        .collect();
    // Una sola persona no lleva el separador ` - ` que distingue una lista
    // con roles de una lista plana de nombres: se repite el segmento (el
    // reparto deduplica) para que se interprete igual que con varias.
    if segments.len() == 1 {
        segments.push(segments[0].clone());
    }
    segments.join(" - ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn qobuz_credit_string_is_split_by_person_and_role() {
        let tags = credit_tags_from_string(
            "Ana Prueba, MainArtist, Composer, Producer - Beto Ejemplo, MixingEngineer, \
             MasteringEngineer - Carla Muestra, Lyricist - Dario Falso, Guitar, Vocals",
        );
        assert_eq!(tags.composer, strings(&["Ana Prueba"]));
        assert_eq!(tags.lyricist, strings(&["Carla Muestra"]));
        assert_eq!(tags.producer, strings(&["Ana Prueba"]));
        assert_eq!(tags.mixer, strings(&["Beto Ejemplo"]));
        assert_eq!(tags.engineer, strings(&["Beto Ejemplo"]));
        assert_eq!(
            tags.performer,
            strings(&["Dario Falso (guitar)", "Dario Falso (vocals)"])
        );
        assert!(tags.arranger.is_empty() && tags.conductor.is_empty() && tags.remixer.is_empty());
    }

    #[test]
    fn composer_lyricist_counts_for_both_tags() {
        let tags = credit_tags_from_string("Ana Prueba, ComposerLyricist - Beto Ejemplo, Arranger");
        assert_eq!(tags.composer, strings(&["Ana Prueba"]));
        assert_eq!(tags.lyricist, strings(&["Ana Prueba"]));
        assert_eq!(tags.arranger, strings(&["Beto Ejemplo"]));
    }

    #[test]
    fn engineer_roles_and_conductor_remixer_are_mapped() {
        let tags = credit_tags_from_string(
            "Ana Prueba, RecordingEngineer - Beto Ejemplo, Engineer - Carla Muestra, Conductor \
             - Dario Falso, Remixer, Mixer",
        );
        assert_eq!(tags.engineer, strings(&["Ana Prueba", "Beto Ejemplo"]));
        assert_eq!(tags.conductor, strings(&["Carla Muestra"]));
        assert_eq!(tags.remixer, strings(&["Dario Falso"]));
        assert_eq!(tags.mixer, strings(&["Dario Falso"]));
    }

    #[test]
    fn generic_roles_and_plain_artist_names_write_nothing() {
        assert!(credit_tags_from_string("Ana Prueba").is_empty());
        assert!(
            credit_tags_from_string("Ana Prueba, MainArtist - Beto Ejemplo, FeaturedArtist")
                .is_empty()
        );
        assert!(credit_tags_from_string("Ana Prueba, Publisher").is_empty());
        assert!(credit_tags_from_string("").is_empty());
    }

    /// Las editoriales llegan como «Music Publisher» o «MusicPublisher»: son
    /// empresas, no intérpretes.
    #[test]
    fn music_publishers_are_not_performers() {
        for role in ["MusicPublisher", "Music Publisher", "Original Publisher"] {
            let raw =
                format!("Editorial Falsa, {role} - Ana Prueba, Guitar - Beto Ejemplo, Producer");
            assert_eq!(
                credit_tags_from_string(&raw).performer,
                strings(&["Ana Prueba (guitar)"]),
                "rol {role}"
            );
        }
        assert_eq!(
            credits_without_business_roles(
                "Ana Prueba, MainArtist - Editorial Falsa, MusicPublisher"
            ),
            "Ana Prueba, MainArtist"
        );
        // Quien además interpreta se queda; una lista plana no se toca.
        for raw in ["Ana Prueba, MusicPublisher, Guitar", "Ana Prueba, Soloist"] {
            assert_eq!(credits_without_business_roles(raw), raw);
        }
    }

    #[test]
    fn a_flat_list_without_authorship_roles_is_left_to_the_raw_tag() {
        assert!(credit_tags_from_string("Ana Prueba, Soloist").is_empty());
        assert!(credit_tags_from_string("Lead Performer, Soloist 3").is_empty());
        // Con el separador de Qobuz sí es una lista de personas con rol.
        let tags = credit_tags_from_string("Ana Prueba, Soloist - Beto Ejemplo, Guitar");
        assert_eq!(
            tags.performer,
            strings(&["Ana Prueba (soloist)", "Beto Ejemplo (guitar)"])
        );
    }

    #[test]
    fn repeated_credits_are_written_once() {
        let tags = credit_tags_from_string(
            "Ana Prueba, Producer - Ana Prueba, Producer - Beto Ejemplo, Producer",
        );
        assert_eq!(tags.producer, strings(&["Ana Prueba", "Beto Ejemplo"]));
    }

    #[test]
    fn role_spelling_variants_land_on_the_same_tag() {
        for role in ["Mixing Engineer", "mixing-engineer", "MixingEngineer"] {
            let tags =
                credit_tags_from_string(&format!("Ana Prueba, {role} - Beto Ejemplo, Guitar"));
            assert_eq!(tags.mixer, strings(&["Ana Prueba"]), "rol {role}");
        }
    }

    #[test]
    fn camel_case_instruments_become_readable_labels() {
        let tags = credit_tags_from_string("Ana Prueba, BackgroundVocals - Beto Ejemplo, Producer");
        assert_eq!(tags.performer, strings(&["Ana Prueba (background vocals)"]));
    }

    /// Respuesta de `tracks/{id}/credits` (fixture, sin red).
    fn tidal_credits_fixture() -> serde_json::Value {
        serde_json::json!([
            {"type": "Producer", "contributors": [{"name": "Ana Prueba", "id": 1}]},
            {"type": "Mixing Engineer", "contributors": [{"name": "Beto Ejemplo", "id": 2}]},
            {"type": "Mastering Engineer", "contributors": [{"name": "Beto Ejemplo", "id": 2}]},
            {"type": "Engineer", "contributors": [{"name": "Carla Muestra"}]},
            {"type": "Lyricist", "contributors": [{"name": "Dario Falso"}]},
            {"type": "Composer", "contributors": [{"name": "Dario Falso"}, {"name": "Eva Dato"}]},
            {"type": "Arranger", "contributors": [{"name": "Eva Dato"}]},
            {"type": "Remixer", "contributors": [{"name": "Gael Otro"}]},
            {"type": "Vocals", "contributors": [{"name": "Ana Prueba"}]},
            {"type": "Guitar", "contributors": [{"name": "Hugo Tercero"}]},
            {"type": "Background Vocals", "contributors": [{"name": "Hugo Tercero"}]},
            {"type": "Associated Performer", "contributors": [{"name": "Hugo Tercero"}]},
            {"type": "Record Label", "contributors": [{"name": "Sello Falso"}]}
        ])
    }

    #[test]
    fn tidal_credits_response_is_mapped_to_per_role_tags() {
        let raw = credit_string_from_tidal_json(&tidal_credits_fixture());
        let tags = credit_tags_from_string(&raw);
        assert_eq!(tags.producer, strings(&["Ana Prueba"]));
        assert_eq!(tags.mixer, strings(&["Beto Ejemplo"]));
        assert_eq!(tags.engineer, strings(&["Beto Ejemplo", "Carla Muestra"]));
        assert_eq!(tags.lyricist, strings(&["Dario Falso"]));
        assert_eq!(tags.composer, strings(&["Dario Falso", "Eva Dato"]));
        assert_eq!(tags.arranger, strings(&["Eva Dato"]));
        assert_eq!(tags.remixer, strings(&["Gael Otro"]));
        assert_eq!(
            tags.performer,
            strings(&[
                "Ana Prueba (vocals)",
                "Hugo Tercero (guitar)",
                "Hugo Tercero (background vocals)"
            ])
        );
        assert!(tags.conductor.is_empty());
        assert_eq!(
            composer_from_credit_string(&raw).as_deref(),
            Some("Dario Falso; Eva Dato")
        );
    }

    #[test]
    fn tidal_credits_accept_the_items_wrapper() {
        let wrapped = serde_json::json!({"items": tidal_credits_fixture()});
        assert_eq!(
            credit_string_from_tidal_json(&wrapped),
            credit_string_from_tidal_json(&tidal_credits_fixture())
        );
    }

    #[test]
    fn tidal_credits_without_usable_entries_give_an_empty_string() {
        for response in [
            serde_json::json!([]),
            serde_json::json!({}),
            serde_json::json!({"items": "no es una lista"}),
            serde_json::json!("texto"),
            serde_json::json!([{"type": "Producer"}, {"contributors": [{"name": "Ana"}]}]),
            serde_json::json!([{"type": "Producer", "contributors": [{"name": "  "}, {}]}]),
        ] {
            assert_eq!(credit_string_from_tidal_json(&response), "", "{response}");
        }
    }

    #[test]
    fn a_single_credited_person_still_gets_per_role_tags() {
        let response = serde_json::json!([
            {"type": "Producer", "contributors": [{"name": "Ana Prueba"}]},
            {"type": "Mixing Engineer", "contributors": [{"name": "Ana Prueba"}]}
        ]);
        let tags = credit_tags_from_string(&credit_string_from_tidal_json(&response));
        assert_eq!(tags.producer, strings(&["Ana Prueba"]));
        assert_eq!(tags.mixer, strings(&["Ana Prueba"]));
        assert!(tags.performer.is_empty());
    }

    #[test]
    fn names_with_commas_or_dashes_do_not_split_the_list() {
        let response = serde_json::json!([
            {"type": "Producer", "contributors": [
                {"name": "Earth, Wind & Fire"}, {"name": "Beto - Ejemplo"}
            ]},
            {"type": "Composer", "contributors": [{"name": "Earth, Wind & Fire"}]}
        ]);
        let tags = credit_tags_from_string(&credit_string_from_tidal_json(&response));
        assert_eq!(
            tags.producer,
            strings(&["Earth, Wind & Fire", "Beto \u{2013} Ejemplo"])
        );
        assert_eq!(tags.composer, strings(&["Earth, Wind & Fire"]));
    }

    #[test]
    fn songwriter_and_masterer_roles_are_authorship_and_engineering() {
        let tags = credit_tags_from_string(
            "Ana Prueba, Songwriter - Beto Ejemplo, Masterer - Carla Muestra, Writer",
        );
        assert_eq!(tags.composer, strings(&["Ana Prueba", "Carla Muestra"]));
        assert_eq!(tags.engineer, strings(&["Beto Ejemplo"]));
        assert!(tags.performer.is_empty());
    }

    #[test]
    fn composer_fallback_is_none_without_a_composer_credit() {
        assert_eq!(composer_from_credit_string(""), None);
        assert_eq!(
            composer_from_credit_string("Ana Prueba, Producer - Beto Ejemplo, Mixer"),
            None
        );
    }

    #[test]
    fn entries_follow_the_declared_key_order() {
        let keys: Vec<&str> = CreditTags::default()
            .entries()
            .iter()
            .map(|(key, _)| *key)
            .collect();
        assert_eq!(keys, CREDIT_VORBIS_KEYS);
    }
}
