// ESLint flat config de la UI (#259). Sin prettier: el formato no se vigila aqui.
// Base: `@eslint/js` recommended + `typescript-eslint` recommended +
// `eslint-plugin-vue` `flat/recommended` + reglas propias de `eslint-local/`.
// El analisis de tipos completo sigue siendo de `vue-tsc --noEmit` (sin
// `recommendedTypeChecked`); las reglas JS/TS sin violaciones previas corren
// en `error` y las 10 con deuda historica en `warn` bajo el ratchet
// `--max-warnings 763` de `ui/package.json` (763 avisos JS/TS; 0 sleeps).
import js from '@eslint/js'
import pluginVue from 'eslint-plugin-vue'
import tseslint from 'typescript-eslint'
import syncifyLocal from './eslint-local/index.js'
import { CURRENT_SCREENS } from './eslint-local/screen-registry.js'

export default [
  { ignores: ['dist/**', 'node_modules/**', 'coverage/**', 'bench/**'] },
  js.configs.recommended,
  ...tseslint.configs.recommended,
  // `tseslint.configs.eslintRecommended` solo apunta a `**/*.ts*`; aplicarlo
  // tambien a `**/*.vue` evita falsos positivos de `no-undef`/`no-redeclare`
  // sobre bloques `<script lang="ts">` ya verificados por `vue-tsc`.
  { ...tseslint.configs.eslintRecommended, files: ['**/*.vue'] },
  ...pluginVue.configs['flat/recommended'],
  {
    // Reglas de estilo puro de `flat/recommended` (formato, orden de atributos,
    // saltos de linea, hyphenation): dan ~8.800 avisos sobre el codigo actual y
    // no detectan errores. Sin prettier no hay quien las cumpla, asi que se
    // apagan; la config conserva las reglas que encuentran fallos reales.
    rules: {
      'vue/max-attributes-per-line': 'off',
      'vue/singleline-html-element-content-newline': 'off',
      'vue/multiline-html-element-content-newline': 'off',
      'vue/html-indent': 'off',
      'vue/html-self-closing': 'off',
      'vue/html-closing-bracket-newline': 'off',
      'vue/html-closing-bracket-spacing': 'off',
      'vue/first-attribute-linebreak': 'off',
      'vue/attributes-order': 'off',
      'vue/attribute-hyphenation': 'off',
      'vue/v-on-event-hyphenation': 'off',
      'vue/block-order': 'off',
    },
  },
  {
    files: ['src/**/*.{ts,vue}'],
    languageOptions: {
      parserOptions: { parser: tseslint.parser, extraFileExtensions: ['.vue'] },
    },
    rules: {
      // `ui/tsconfig.json` no fija `allowUnreachableCode: false`, asi que
      // mantenemos `no-unreachable` en `error` (0 violaciones previas).
      'no-unreachable': 'error',
    },
  },
  {
    files: ['src/**/*.ts'],
    languageOptions: { parser: tseslint.parser },
  },
  {
    // Ratchet de avisos JS/TS (`--max-warnings 763` en `ui/package.json`):
    // reglas de `@eslint/js` y `tseslint.configs.recommended` con deuda previa
    // al habilitarlas. El resto permanece en `error`. Al limpiar deuda, bajar
    // `--max-warnings` y promover a `error` cuando llegue a 0.
    // Baseline (763 JS/TS):
    //   @typescript-eslint/no-explicit-any (433), @typescript-eslint/no-unused-vars (309),
    //   no-empty (6), prefer-const (5), no-useless-escape (4),
    //   @typescript-eslint/no-empty-object-type (2), no-self-assign (1),
    //   no-control-regex (1), no-useless-catch (1), no-unexpected-multiline (1).
    rules: {
      '@typescript-eslint/no-explicit-any': 'warn',
      '@typescript-eslint/no-unused-vars': 'warn',
      '@typescript-eslint/no-empty-object-type': 'warn',
      'no-empty': 'warn',
      'prefer-const': 'warn',
      'no-useless-escape': 'warn',
      'no-self-assign': 'warn',
      'no-control-regex': 'warn',
      'no-useless-catch': 'warn',
      'no-unexpected-multiline': 'warn',
    },
  },
  {
    // Hallazgo real que no es un arreglo mecanico: la rama «No Filter Results»
    // de LibraryView repite la condicion de «No Tracks» y nunca se ejecuta;
    // decidir su condicion correcta es un cambio de comportamiento. Queda en
    // `warn` hasta el issue post-beta #840.
    files: ['src/**/*.vue'],
    rules: { 'vue/no-dupe-v-else-if': 'warn' },
  },
  {
    // Componentes de prueba y prototipos: nombres de una palabra y varios
    // componentes por fichero son normales en un spec.
    files: ['src/__tests__/**/*.{ts,vue}'],
    rules: {
      'vue/multi-word-component-names': 'off',
      'vue/one-component-per-file': 'off',
    },
  },
  {
    // Vue 3 + TypeScript: una prop opcional (`foo?: string`) vale `undefined`
    // sin `withDefaults`; la regla es herencia de Vue 2 y no detecta fallos.
    files: ['src/**/*.vue'],
    rules: { 'vue/require-default-prop': 'off' },
  },
  {
    files: ['src/views/__prototype__/**/*.vue'],
    rules: { 'vue/multi-word-component-names': 'off' },
  },
  {
    files: ['src/__tests__/**/*.{ts,vue}'],
    plugins: { syncify: syncifyLocal },
    rules: {
      'syncify/quarantine-only': 'error',
      // Todos los sleeps reales en specs ya fueron migrados a tiempo virtual;
      // cualquier nuevo sleep falla el lint directamente.
      'syncify/no-sleep-in-tests': 'error',
    },
  },
  {
    files: ['src/**/*.{ts,vue}'],
    ignores: ['src/composables/useActionError.ts', 'src/api/resilience.ts'],
    plugins: { syncify: syncifyLocal },
    rules: { 'syncify/no-inline-error-extraction': 'error' },
  },
  {
    // Escala del sistema de diseno Syncify Default (tokens en
    // src/styles/tokens.css): colores por token, sin dark: / paletas crudas /
    // alias legacy, espaciado 4/8/10/12/14/16/20/24/32, radios 4/8/12, texto
    // clicable >= 12px, objetivos >= 32px y sin texto atenuado con opacidad.
    // La lista canónica vive en eslint-local/screen-registry.js.
    files: CURRENT_SCREENS,
    plugins: { syncify: syncifyLocal },
    rules: {
      'syncify/design-scale': 'error',
      'syncify/accessible-table-semantics': 'error',
      'syncify/no-skipped-heading-levels': 'error',
    },
  },
]
