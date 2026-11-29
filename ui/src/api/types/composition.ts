/**
 * Composición de WebKitGTK (WK03b, #434).
 *
 * Los valores son los nombres de cable de `CompositionMode` en Rust
 * (`serde(rename_all = "lowercase")`): `acelerado` no es un alias.
 */
export type CompositionMode = 'compatible' | 'auto' | 'accelerated';

/** Descripción presentable de cada modo en Ajustes. */
export interface CompositionModeOption {
    id: CompositionMode;
    label: string;
    summary: string;
}
