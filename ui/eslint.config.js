// ESLint flat config de la UI (#259). Sin prettier: el formato no se vigila aqui.
// Base: eslint-plugin-vue `flat/recommended` + dos reglas propias de specs
// (eslint-local/index.js). El analisis de tipos sigue siendo de `vue-tsc`; el
// parser de TypeScript solo existe para que ESLint lea `<script lang="ts">`
// y los `.ts`.
import pluginVue from 'eslint-plugin-vue'
import tseslint from 'typescript-eslint'
import syncifyLocal from './eslint-local/index.js'

export default [
  { ignores: ['dist/**', 'node_modules/**', 'coverage/**', 'bench/**'] },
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
  },
  {
    files: ['src/**/*.ts'],
    languageOptions: { parser: tseslint.parser },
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
      // `warn` + `--max-warnings` en `npm run lint`: los sleeps que existen hoy
      // los migra #258 a tiempo virtual; el tope solo baja y un sleep nuevo
      // sube el recuento y rompe el job.
      'syncify/no-sleep-in-tests': 'warn',
    },
  },
  {
    // Escala del sistema de diseno Syncify Default (tokens en
    // src/styles/tokens.css): colores por token, espaciado 4/8/12/16/20/24/32,
    // radios 4/8/12, texto clicable >= 12px, objetivos >= 32px y sin texto
    // atenuado con opacidad. Rige en las pantallas ya rediseñadas en Tinta; cada
    // pantalla que se rediseña se suma a esta lista.
    files: [
      'src/components/shell/**/*.vue',
      'src/components/StatusBar.vue',
      'src/components/LibraryTabs.vue',
      'src/views/DashboardView.vue',
    ],
    plugins: { syncify: syncifyLocal },
    rules: { 'syncify/design-scale': 'error' },
  },
]
