<script setup lang="ts">
/**
 * Multi-pane workspace shell shared by Playlists, Reviews, Metadata, Lyrics,
 * and Settings. Rail and inspector widths come from `tokens.css` so layout
 * proportions can be tuned globally in one place.
 */
withDefaults(
  defineProps<{
    railWidth?: string
    inspectorWidth?: string
    showRail?: boolean
    showInspector?: boolean
  }>(),
  {
    railWidth: 'var(--split-rail-w)',
    inspectorWidth: 'var(--split-inspector-w)',
    showRail: true,
    showInspector: false,
  },
)
</script>

<template>
  <div class="workspace-split">
    <aside
      v-if="showRail && $slots.rail"
      class="workspace-split__rail"
      :style="{ width: railWidth }"
    >
      <slot name="rail" />
    </aside>
    <div class="workspace-split__main">
      <slot />
    </div>
    <aside
      v-if="showInspector && $slots.inspector"
      class="workspace-split__inspector"
      :style="{ width: inspectorWidth }"
    >
      <slot name="inspector" />
    </aside>
  </div>
</template>

<style scoped>
.workspace-split {
  display: flex;
  flex: 1;
  min-width: 0;
  min-height: 0;
  width: 100%;
  height: 100%;
  overflow: hidden;
  background: var(--bg-base);
}

.workspace-split__rail {
  flex-shrink: 0;
  min-height: 0;
  overflow: auto;
  border-right: 1px solid var(--border);
  background: var(--bg-shell);
}

.workspace-split__main {
  display: flex;
  flex: 1;
  flex-direction: column;
  min-width: 0;
  min-height: 0;
  overflow: hidden;
}

.workspace-split__inspector {
  flex-shrink: 0;
  min-height: 0;
  overflow: auto;
  border-left: 1px solid var(--border);
  background: var(--surface-1);
}

@container page-content (max-width: 820px) {
  .workspace-split {
    flex-direction: column;
  }
  .workspace-split__rail,
  .workspace-split__inspector {
    width: 100% !important;
    max-height: 40%;
    border-right: 0;
    border-left: 0;
  }
  .workspace-split__rail {
    border-bottom: 1px solid var(--border);
  }
  .workspace-split__inspector {
    border-top: 1px solid var(--border);
  }
}
</style>
