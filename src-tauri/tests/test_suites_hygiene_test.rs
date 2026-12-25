//! Con `autotests = false`, Cargo solo compila los objetivos declarados: un
//! fichero nuevo de `tests/` que nadie declare no se ejecutaría y tampoco
//! fallaría. Esta puerta exige que cada uno esté en una suite, y solo en una.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// Suites (o `Cargo.toml`) que declaran cada fichero de `tests/`.
fn declarations(manifest_dir: &Path) -> BTreeMap<String, Vec<String>> {
    let mut found: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let manifest = fs::read_to_string(manifest_dir.join("Cargo.toml")).unwrap();
    for line in manifest.lines() {
        let file = line
            .trim()
            .strip_prefix("path = \"tests/")
            .and_then(|rest| rest.strip_suffix('"'));
        if let Some(file) = file.filter(|file| !file.contains('/')) {
            found
                .entry(file.to_owned())
                .or_default()
                .push("Cargo.toml".to_owned());
        }
    }
    for entry in fs::read_dir(manifest_dir.join("tests/suites")).unwrap() {
        let path = entry.unwrap().path();
        let suite = path.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            manifest.contains(&format!("path = \"tests/suites/{suite}\"")),
            "tests/suites/{suite} no tiene su [[test]] en Cargo.toml: no se compila"
        );
        for line in fs::read_to_string(&path).unwrap().lines() {
            let file = line
                .strip_prefix("#[path = \"../")
                .and_then(|rest| rest.strip_suffix("\"]"));
            if let Some(file) = file {
                found
                    .entry(file.to_owned())
                    .or_default()
                    .push(suite.clone());
            }
        }
    }
    found
}

#[test]
fn every_test_file_belongs_to_exactly_one_suite() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let declared = declarations(manifest_dir);
    let mut problems = Vec::new();
    for entry in fs::read_dir(manifest_dir.join("tests")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|extension| extension != "rs") {
            continue;
        }
        let file = path.file_name().unwrap().to_string_lossy().into_owned();
        match declared.get(&file).map(Vec::as_slice) {
            None => problems.push(format!("{file}: no está en ninguna suite, no se ejecuta")),
            Some([_]) => {}
            Some(suites) => problems.push(format!("{file}: repetido en {}", suites.join(", "))),
        }
    }
    assert!(
        problems.is_empty(),
        "añade cada fichero a una suite de tests/suites/ (ver tests/README.md):\n{}",
        problems.join("\n")
    );
}
