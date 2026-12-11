/**
 * Memoria de posición de scroll por clave, viva mientras dure la sesión de la
 * app. Las vistas que no están en KeepAlive (p. ej. Favoritos) se desmontan al
 * abrir una ficha; al volver, la lista vuelve a cargarse y el scroll quedaba
 * en 0 (#797). Guardan aquí el offset y lo restauran cuando hay contenido.
 */
const positions = new Map<string, number>()

export function saveScrollPosition(key: string, top: number): void {
  if (top > 0) positions.set(key, top)
  else positions.delete(key)
}

export function getScrollPosition(key: string): number {
  return positions.get(key) ?? 0
}

export function clearScrollPositionsForTests(): void {
  positions.clear()
}
