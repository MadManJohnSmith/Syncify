import { defineConfig } from 'vitest/config';
import base from './vitest.config';

/**
 * Banco manual de la cola de 30k (#149).
 *
 * La suite normal (`npm --prefix ui run test:run`) mantiene sus dos globs
 * (`src/**`). Este config solo se usa a mano:
 *
 *   npm --prefix ui run test:run -- --config vitest.bench.config.ts
 *
 * Sustituye `test.include` en vez de fusionarlo: `mergeConfig` concatena los
 * arrays y arrastraría la suite entera. Los ficheros de `bench/` no entran en
 * el recuento de tests UI del AGENTS.md (viven fuera de `ui/src`).
 */
const baseConfig = base as Record<string, unknown>;
const baseTest = { ...((baseConfig.test ?? {}) as Record<string, unknown>) };
delete baseTest.projects;

export default defineConfig({
    ...baseConfig,
    test: {
        ...baseTest,
        environment: 'jsdom',
        include: ['bench/**/*.spec.ts'],
        // El render de 30k filas en jsdom es lento por diseño; el límite solo
        // evita que una regresión cuelgue la corrida.
        testTimeout: 180_000,
        hookTimeout: 60_000,
        fileParallelism: false,
    },
});
