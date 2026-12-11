/**
 * Fondo de una fila de pista en listas con rayado alterno (#794).
 *
 * El rayado, el «sonando» y el resaltado puntual compartían especificidad con
 * el fondo de selección, así que en las filas impares ganaba el rayado y la
 * selección con Shift se veía escalonada. Aquí el estado seleccionado gana
 * siempre y es el único fondo de la fila.
 */
export interface TrackRowState {
  selected: boolean
  odd: boolean
  playing: boolean
  highlighted: boolean
}

export function trackRowBackground(state: TrackRowState): string {
  if (state.selected) return 'bg-accent-soft'
  if (state.highlighted) return 'bg-primary/10 ring-1 ring-inset ring-primary'
  if (state.playing) return 'bg-primary/5'
  return state.odd ? 'bg-surface/30' : ''
}
