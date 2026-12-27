<template>
  <!-- Stretched native button overlay for composite rows and cards that contain
       nested interactive controls (checkboxes, action buttons, links).
       Place as a direct child of a `relative` container and give sibling
       interactive controls `relative z-10` so no interactive element is ever
       nested inside another `<button>`. -->
  <button
    type="button"
    :class="[
      'stretched-button absolute inset-0 appearance-none border-0 bg-transparent p-0 focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent',
      roundedClass,
    ]"
    :aria-label="label"
    :aria-expanded="expanded"
    :aria-pressed="pressed"
    :title="title"
  />
</template>

<script setup lang="ts">
withDefaults(defineProps<{
  label: string
  title?: string
  roundedClass?: string
  expanded?: boolean
  pressed?: boolean
}>(), {
  title: undefined,
  roundedClass: '',
  expanded: undefined,
  pressed: undefined,
})
</script>

<style scoped>
.stretched-button {
  cursor: pointer;
}
</style>
