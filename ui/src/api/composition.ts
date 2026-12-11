/**
 * Composition settings API (WK03b, #434).
 *
 * The composition policy (three modes, precedence and recovery) lives in Rust
 * (`webkit_probe::policy`, #433). This module is the only door the UI has to
 * that preference: the Settings view must import it instead of invoking Tauri
 * directly, so a command rename or a payload change has one place to update.
 *
 * The backend persists a bare `"compatible" | "auto" | "accelerated"` string;
 * `normalizeCompositionMode` also tolerates a `{ mode }` envelope and any
 * unknown payload by falling back to `compatible`, the same safe default as
 * the Rust policy.
 */

import { invokeCommand } from './tauri';
import { asRecord, asString } from './normalize';
import { trackSave } from './saveStatus';
import type { CompositionMode, CompositionModeOption } from './types';

export const COMPOSITION_MODES: readonly CompositionMode[] = [
    'compatible',
    'auto',
    'accelerated',
];

/** Modes in display order, with the copy the Settings view renders. */
export const COMPOSITION_MODE_OPTIONS: readonly CompositionModeOption[] = [
    {
        id: 'compatible',
        label: 'Compatible',
        summary:
            'Keeps WebKitGTK on the EGL-free path: everything is painted by the CPU. Use it if the accelerated window stays black or flickers.',
    },
    {
        id: 'auto',
        label: 'Automatic',
        summary:
            'Default on Linux. Accelerates only when the startup probe supports this environment and no previous accelerated attempt failed on it.',
    },
    {
        id: 'accelerated',
        label: 'Accelerated',
        summary:
            'Forces accelerated compositing without consulting the probe. Use only on hardware already known to work; if the window stays black, launch with --syncify-compatible.',
    },
];

/** `true` when the string is one of the three wire values. */
export function isCompositionMode(value: string): value is CompositionMode {
    return (COMPOSITION_MODES as readonly string[]).includes(value);
}

/** Maps whatever the backend returned to a renderable mode. */
export function normalizeCompositionMode(raw: unknown): CompositionMode {
    const direct = asString(raw);
    const nested = asString(asRecord(raw)?.mode);
    const value = direct || nested;
    return isCompositionMode(value) ? value : 'compatible';
}

/** Read the persisted preference that the next startup will apply. */
export async function getCompositionMode(): Promise<CompositionMode> {
    return normalizeCompositionMode(
        await invokeCommand<unknown>('get_composition_mode'),
    );
}

/** Persist a mode; it takes effect on the next start. */
export async function setCompositionMode(mode: CompositionMode): Promise<CompositionMode> {
    return normalizeCompositionMode(
        await trackSave(invokeCommand<unknown>('set_composition_mode', { mode })),
    );
}

export const compositionApi = {
    getCompositionMode,
    setCompositionMode,
};
