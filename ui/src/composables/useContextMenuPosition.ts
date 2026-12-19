export interface ContextMenuBoundsInput {
  anchorX: number
  anchorY: number
  menuWidth: number
  menuHeight: number
  viewportWidth: number
  viewportHeight: number
  padding?: number
  submenuWidth?: number
  submenuHeight?: number
}

export interface ContextMenuPlacement {
  x: number
  y: number
  openSubmenuLeft: boolean
  openSubmenuUp: boolean
}

export function clampContextMenuPosition(input: ContextMenuBoundsInput): ContextMenuPlacement {
  const {
    anchorX,
    anchorY,
    menuWidth,
    menuHeight,
    viewportWidth,
    viewportHeight,
    padding = 8,
    submenuWidth = 200,
    submenuHeight = 180,
  } = input

  const maxX = Math.max(padding, viewportWidth - menuWidth - padding)
  const maxY = Math.max(padding, viewportHeight - menuHeight - padding)

  let rawX = anchorX
  if (anchorX + menuWidth + padding > viewportWidth) {
    const flippedX = anchorX - menuWidth
    rawX = flippedX >= padding ? flippedX : maxX
  }

  let rawY = anchorY
  if (anchorY + menuHeight + padding > viewportHeight) {
    const flippedY = anchorY - menuHeight
    rawY = flippedY >= padding ? flippedY : maxY
  }

  const x = Math.min(Math.max(padding, rawX), maxX)
  const y = Math.min(Math.max(padding, rawY), maxY)

  return {
    x,
    y,
    openSubmenuLeft: x + menuWidth + submenuWidth > viewportWidth - padding,
    openSubmenuUp: y + menuHeight > viewportHeight - submenuHeight,
  }
}

export function measureAndClampContextMenu(
  el: HTMLElement | null | undefined,
  anchorX: number,
  anchorY: number,
  fallbackWidth: number,
  fallbackHeight: number,
  padding = 8,
): ContextMenuPlacement {
  const rect = el?.getBoundingClientRect()
  const menuWidth = rect && rect.width > 0 ? rect.width : fallbackWidth
  const menuHeight = rect && rect.height > 0 ? rect.height : fallbackHeight
  const viewportWidth = (typeof window !== 'undefined' && window.innerWidth) || 1200
  const viewportHeight = (typeof window !== 'undefined' && window.innerHeight) || 800

  return clampContextMenuPosition({
    anchorX,
    anchorY,
    menuWidth,
    menuHeight,
    viewportWidth,
    viewportHeight,
    padding,
  })
}
