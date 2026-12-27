<script setup lang="ts">
/**
 * Persistent visually-hidden ARIA live regions mounted once in App.vue.
 * Keeping polite and assertive nodes permanently in the DOM avoids missed
 * first announcements across VoiceOver, NVDA, and JAWS WebViews (WCAG 4.1.3).
 */
import { useLiveAnnouncer } from '@/composables/useLiveAnnouncer'

const { politeMessage, assertiveMessage } = useLiveAnnouncer()
</script>

<template>
  <div class="sr-only" data-testid="live-announcer">
    <div
      role="status"
      aria-live="polite"
      aria-atomic="true"
      data-testid="live-announcer-polite"
    >{{ politeMessage }}</div>
    <div
      role="alert"
      aria-live="assertive"
      aria-atomic="true"
      data-testid="live-announcer-assertive"
    >{{ assertiveMessage }}</div>
  </div>
</template>
