import type { InjectionKey } from 'vue'

/** Dentro de PageHeader, los contadores se pintan como texto (#19, pruebas v0.6.6). */
export const PLAIN_COUNTS_KEY: InjectionKey<boolean> = Symbol('plain-counts')
