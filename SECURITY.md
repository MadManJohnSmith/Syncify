[English](#english) · [Español](#español)

# Security Policy

## English

### Supported versions

| Version | Supported |
|---|---|
| `v0.6.6` (current stabilization release) | Yes |
| `v1.0.0` (upcoming beta exit) | Yes |
| Older releases | No |

### Reporting a vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities.

Instead, report privately through GitHub Security Advisories:
<https://github.com/MadManJohnSmith/Syncify/security/advisories/new>

Include, if possible:
- Syncify version, OS, and installation type (AppImage, DEB, tarball, Windows installer/portable, or source build).
- Steps to reproduce or a minimal proof of concept.
- Impact assessment (credential exposure, path traversal, arbitrary execution, etc.).

Never attach real account cookies, tokens (`sp_dc`, Musixmatch `usertoken`, OAuth tokens), API secrets, `.crypto_key`, or unredacted databases/logs.

### How Syncify stores secrets

- Service credentials and optional lyrics source credentials are encrypted and stored inside Syncify's local SQLite database.
- The encryption key lives in your OS keyring (Secret Service on Linux, Credential Manager on Windows) when available, and falls back to a `.crypto_key` file (`0600` permissions) in your user config folder, separate from the database, when no keyring is available.
- Diagnostic snapshots produced by `tools/debug-snapshot.sh` redact known secrets and account identifiers before you review and share them.

---

## Español

### Versiones con soporte

| Versión | Soporte |
|---|---|
| `v0.6.6` (estabilización actual) | Sí |
| `v1.0.0` (próxima salida de beta) | Sí |
| Versiones anteriores | No |

### Reportar una vulnerabilidad

Por favor **no** abras un issue público en GitHub para reportar problemas de seguridad.

Repórtalos en privado mediante GitHub Security Advisories:
<https://github.com/MadManJohnSmith/Syncify/security/advisories/new>

Incluye, si es posible:
- Versión de Syncify, sistema operativo y tipo de instalación (AppImage, DEB, tarball, instalador/portable de Windows o compilación desde fuente).
- Pasos para reproducir o una prueba de concepto mínima.
- Impacto estimado (exposición de credenciales, path traversal, ejecución arbitraria, etc.).

No adjuntes nunca cookies reales, tokens (`sp_dc`, `usertoken` de Musixmatch, tokens OAuth), claves de API, `.crypto_key` ni bases de datos o logs sin redactar.

### Cómo guarda Syncify los secretos

- Las credenciales de servicios y las credenciales opcionales de fuentes de letras se cifran y se guardan en la base de datos SQLite local de Syncify.
- La clave de cifrado vive en el llavero del sistema operativo (Secret Service en Linux, Administrador de credenciales en Windows) cuando está disponible, y cae a un archivo `.crypto_key` con permisos `0600` en tu carpeta de configuración (aparte de la base de datos) cuando no hay llavero disponible.
- Las instantáneas de diagnóstico generadas con `tools/debug-snapshot.sh` redactan secretos e identificadores conocidos antes de que los revises y compartas.
