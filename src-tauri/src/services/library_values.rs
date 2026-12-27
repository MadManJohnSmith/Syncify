//! Formas canónicas de dos datos que cada proveedor escribe a su manera
//! (#890): el ISRC y la fecha de publicación.
//!
//! Las usan las importaciones al escribir y `library_data_repair` sobre lo que
//! ya está guardado, para que no existan dos definiciones de «dato válido».

use chrono::Datelike;

use crate::services::track_identity::normalize_isrc;

/// ISRC sin guiones ni espacios y en mayúsculas; `None` si no hay caracteres alfanuméricos ASCII.
pub fn canonical_isrc(raw: Option<&str>) -> Option<String> {
    raw.map(normalize_isrc)
        .filter(|value| value.chars().any(|c| c.is_ascii_alphanumeric()))
}

/// Margen para lanzamientos anunciados. Más allá es un centinela (`2500-12-31`).
const YEARS_AHEAD: i32 = 2;
/// Antes de la primera grabación sonora no hay publicación posible.
const FIRST_YEAR: i32 = 1860;

fn plausible_year(year: i32) -> bool {
    (FIRST_YEAR..=chrono::Utc::now().year() + YEARS_AHEAD).contains(&year)
}

/// Fecha desde segundos Unix. `0` es «sin dato»; un valor negativo es un disco
/// anterior a 1970 y se conserva.
pub fn date_from_unix(seconds: i64) -> Option<String> {
    if seconds == 0 {
        return None;
    }
    let date = chrono::DateTime::from_timestamp(seconds, 0)?.date_naive();
    plausible_year(date.year()).then(|| date.format("%Y-%m-%d").to_string())
}

/// Fecha tal como se guarda: `AAAA`, `AAAA-MM` o `AAAA-MM-DD…`. Un número
/// largo es un instante Unix (Qobuz lo guardaba así) y se convierte. El
/// centinela `1970-01-01`, los años imposibles y el texto sin año se descartan.
pub fn release_date(raw: &str) -> Option<String> {
    let value = raw.trim();
    let digits = value.strip_prefix('-').unwrap_or(value);
    if digits.len() > 4 && digits.bytes().all(|b| b.is_ascii_digit()) {
        if digits.len() == 8 && (value.starts_with("19") || value.starts_with("20")) {
            return release_date(&format!("{}-{}-{}", &value[..4], &value[4..6], &value[6..]));
        }
        return date_from_unix(value.parse().ok()?);
    }
    if value.starts_with("1970-01-01") {
        return None;
    }
    let year: i32 = value.get(..4)?.parse().ok()?;
    plausible_year(year).then(|| value.to_string())
}

/// [`release_date`] sobre un campo opcional de proveedor.
pub fn release_date_opt(raw: Option<&str>) -> Option<String> {
    raw.and_then(release_date)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isrc_loses_dashes_and_case() {
        assert_eq!(
            canonical_isrc(Some("us-um7-16-07007")).as_deref(),
            Some("USUM71607007")
        );
        assert_eq!(canonical_isrc(Some(" - ")), None);
        assert_eq!(canonical_isrc(Some("???")), None);
        assert_eq!(canonical_isrc(None), None);
    }

    #[test]
    fn sentinel_and_impossible_dates_are_dropped() {
        for bad in [
            "1970-01-01",
            "1970-01-01T00:00:00Z",
            "2500-12-31",
            "0000-00-00",
            "",
            "soon",
        ] {
            assert_eq!(release_date(bad), None, "{bad}");
        }
        assert_eq!(date_from_unix(0), None);
    }

    #[test]
    fn real_dates_survive_in_every_precision() {
        for good in ["1969", "1969-09", "1969-09-26", "1970-05-08"] {
            assert_eq!(release_date(good).as_deref(), Some(good));
        }
        // Antes de 1970 el instante es negativo y es real.
        assert_eq!(date_from_unix(-8_380_800).as_deref(), Some("1969-09-26"));
        assert_eq!(release_date("981158400").as_deref(), Some("2001-02-03"));
        assert_eq!(release_date("20010203").as_deref(), Some("2001-02-03"));
    }
}
