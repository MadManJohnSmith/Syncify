/**
 * Insignias de calidad que comparten Biblioteca y Descargas, para que la misma
 * pista tenga el mismo aspecto en las dos pestañas.
 *
 * Los estilos e iniciales de proveedores viven ahora en `utils/serviceMetadata.ts`.
 */

export function getQualityStyle(quality: string): string {
  const q = quality.toUpperCase()
  if (q.includes('24/') || q.includes('24-BIT') || q.includes('HI-RES') || q.includes('HIRES')) {
    return 'bg-quality-gold/15 text-quality-gold border-quality-gold/35 font-semibold'
  } else if (q.includes('16/') || q.includes('16-BIT') || q === 'FLAC' || q.includes('LOSSLESS') || q.includes('CD')) {
    return 'bg-quality-silver/15 text-quality-silver border-quality-silver/30 font-medium'
  } else if (q.includes('AAC') || q.includes('M4A') || q.includes('320')) {
    return 'bg-warn/10 text-warn border-warn/30 font-medium'
  } else {
    return 'bg-elevated text-ink-2 border-line'
  }
}
