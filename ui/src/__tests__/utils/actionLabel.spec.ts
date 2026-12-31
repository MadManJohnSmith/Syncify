import { describe, expect, it } from 'vitest'
import { formatActionLabel } from '@/utils/actionLabel'

describe('formatActionLabel', () => {
  it('joins visible action label and item name in prefix order (WCAG 2.2 SC 2.5.3)', () => {
    expect(formatActionLabel('Remove', 'Spotify Personal')).toBe('Remove Spotify Personal')
    expect(formatActionLabel('Pause', 'Daily Favorites Sync')).toBe('Pause Daily Favorites Sync')
    expect(formatActionLabel('Play playlist', 'Road Trip')).toBe('Play playlist Road Trip')
  })

  it('trims whitespace around action and item', () => {
    expect(formatActionLabel('  Re-sync ', '  Tidal HiFi  ')).toBe('Re-sync Tidal HiFi')
  })

  it('falls back to the action alone when item is empty, whitespace, null, or undefined', () => {
    expect(formatActionLabel('Delete', '')).toBe('Delete')
    expect(formatActionLabel('Delete', '   ')).toBe('Delete')
    expect(formatActionLabel('Delete', null)).toBe('Delete')
    expect(formatActionLabel('Delete', undefined)).toBe('Delete')
    expect(formatActionLabel('Delete')).toBe('Delete')
  })

  it('preserves reactive action text as the exact accessible name prefix', () => {
    for (const action of ['Run now', 'Running…', 'Pause', 'Resume', 'Retry failed', 'Retrying…']) {
      const label = formatActionLabel(action, 'Weekly Sync')
      expect(label.startsWith(action)).toBe(true)
    }
  })
})
