// ESLint flat config de la UI (#259). Sin prettier: el formato no se vigila aqui.
// Base: `@eslint/js` recommended + `typescript-eslint` recommended +
// `eslint-plugin-vue` `flat/recommended` + reglas propias de `eslint-local/`.
// El analisis de tipos completo sigue siendo de `vue-tsc --noEmit` (sin
// `recommendedTypeChecked`); las reglas JS/TS sin violaciones previas corren
// en `error` y la unica con deuda historica en `warn` bajo el ratchet bidireccional
// por regla y ambito `RULE_WARNING_FLOORS` de `ui/scripts/eslint-ratchet.mjs`
// (`@typescript-eslint/no-explicit-any`: production 139, test 214, scripts 22;
// 375 avisos JS/TS en total; 0 sleeps).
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
    // Ratchet bidireccional por regla y ambito de avisos JS/TS (`RULE_WARNING_FLOORS`
    // en `ui/scripts/eslint-ratchet.mjs`, ejecutado por `npm run lint`): falla si
    // cualquier ambito sube, baja sin rebajar su suelo en el mismo PR, o aparece
    // una regla en `warn` fuera de `RULE_WARNING_FLOORS`.
    // El resto de reglas de `@eslint/js`, `tseslint.configs.recommended` y
    // `eslint-plugin-vue` corren en `error`. Al limpiar deuda, bajar el suelo del
    // ambito correspondiente en `RULE_WARNING_FLOORS` y promoverlo a `error`
    // cuando llegue a 0.
    // Baseline (375 JS/TS):
    //   @typescript-eslint/no-explicit-any (production: 139, test: 214, scripts: 22; total: 375).
    rules: {
      '@typescript-eslint/no-explicit-any': 'warn',
      '@typescript-eslint/no-unused-vars': [
        'error',
        {
          argsIgnorePattern: '^_',
          varsIgnorePattern: '^_',
          caughtErrorsIgnorePattern: '^_',
        },
      ],
    },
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
