import { onBeforeUnmount, watch } from 'vue'

/**
 * One Escape closes one panel: the most recently opened one owns the key.
 * Panels listening on their own all answered the same event, so two open
 * panels closed together.
 */
const layers: Array<() => void> = []

function onKeydown(event: KeyboardEvent) {
  if (event.key !== 'Escape' || event.defaultPrevented) return
  const close = layers[layers.length - 1]
  if (!close) return
  event.preventDefault()
  // Window-level handlers (overlay navigation) must not act on it too.
  event.stopPropagation()
  close()
}

export function useEscapeLayer(isOpen: () => boolean, close: () => void) {
  const layer = () => close()

  function release() {
    const index = layers.indexOf(layer)
    if (index === -1) return
    layers.splice(index, 1)
    if (!layers.length) document.removeEventListener('keydown', onKeydown)
  }

  watch(isOpen, (open) => {
    release()
    if (!open) return
    if (!layers.length) document.addEventListener('keydown', onKeydown)
    layers.push(layer)
  }, { immediate: true })

  onBeforeUnmount(release)
}
