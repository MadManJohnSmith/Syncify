/**
 * Insignias de servicio y calidad que comparten Biblioteca y Descargas, para
 * que la misma pista tenga el mismo aspecto en las dos pestañas.
 */
import { formatServiceName } from '@/composables/useGlobalTasks'

export function getServiceStyle(service: string): string {
  const normalized = service.toLowerCase().trim()
  const styles: Record<string, string> = {
    'spotify': 'bg-[#1ed760] text-black',
    'qobuz': 'bg-[#1a8fe3] text-white',
    'tidal': 'bg-black text-white border border-gray-600',
    'deezer': 'bg-[#ff0092] text-white',
    'soundcloud': 'bg-[#ff5500] text-white',
    'apple music': 'bg-gradient-to-br from-[#fc3c44] to-[#8c1c5c] text-white',
    'apple': 'bg-gradient-to-br from-[#fc3c44] to-[#8c1c5c] text-white',
  }
  return styles[normalized] || 'bg-gray-500 text-white'
}

export function getServiceIcon(service: string): string {
  // L-07: formatServiceName decides the canonical name (the same formatter the
  // rest of the app uses) and the initial comes from it, so two sets of aliases
  // ('apple' / 'apple music') cannot diverge from each other.
  const canonical = formatServiceName(service).trim()
  const short: Record<string, string> = {
    'Spotify': 'S',
    'Qobuz': 'Q',
    'Tidal': 'T',
    'Deezer': 'D',
    'SoundCloud': 'SC',
    'Apple Music': 'AM',
    'Local': 'L',
  }
  return short[canonical] || canonical.charAt(0).toUpperCase() || '?'
}

export function getQualityStyle(quality: string): string {
  const q = quality.toUpperCase()
  if (q.includes('24/') || q.includes('24-BIT') || q.includes('HI-RES') || q.includes('HIRES')) {
    return 'bg-quality-gold/10 text-quality-gold border-quality-gold/20 font-bold'
  } else if (q.includes('16/') || q.includes('16-BIT') || q === 'FLAC' || q.includes('LOSSLESS') || q.includes('CD')) {
    return 'bg-quality-silver/10 text-quality-silver border-quality-silver/20 font-medium'
  } else if (q.includes('AAC') || q.includes('M4A') || q.includes('320')) {
    return 'bg-amber-500/10 text-amber-500 border-amber-500/20 font-medium'
  } else {
    return 'bg-gray-500/10 text-gray-400 border-gray-500/20'
  }
}
