import { onActivated, onBeforeUnmount, onDeactivated, watch } from 'vue'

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

  // Una vista en KeepAlive sigue viva sin verse: no puede quedarse con la tecla.
  let active = true

  function claim() {
    release()
    if (!active || !isOpen()) return
    if (!layers.length) document.addEventListener('keydown', onKeydown)
    layers.push(layer)
  }

  watch(isOpen, claim, { immediate: true })

  onDeactivated(() => {
    active = false
    release()
  })
  onActivated(() => {
    if (active) return
    active = true
    claim()
  })
  onBeforeUnmount(release)
}
