# Pruebas de integración de `syncify-tauri`

Cada fichero `*.rs` de esta carpeta es un módulo de una **suite** de
`suites/`. Cargo enlaza un binario por suite en vez de uno por fichero:
enlazar cientos de binarios con las mismas ~500 dependencias era la mayor
parte del coste de compilar las pruebas.

`batch_50_audit_test` es la excepción: tiene su propio binario porque
`.config/nextest.toml` y el CI lo nombran para correrlo serializado.

## Añadir una prueba

1. Crea el fichero aquí, como siempre.
2. Declara el módulo en la suite que corresponda:

   ```rust
   #[path = "../mi_cambio_test.rs"]
   mod mi_cambio_test;
   ```

`Cargo.toml` lleva `autotests = false`, así que un fichero sin declarar no se
compila. `test_suites_hygiene_test` falla si queda alguno fuera o repetido.

## Correr un solo fichero

```bash
cargo nextest run -p syncify-tauri --features test-helpers -E 'test(/^mi_cambio_test::/)'
cargo nextest run -p syncify-tauri --features test-helpers --test downloads   # una suite
```

Usa nextest: corre cada prueba en su propio proceso. Con `cargo test`, las de
una suite comparten proceso, y unas veinte cambian variables de entorno.
