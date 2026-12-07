import { describe, it, expect, vi, beforeEach } from 'vitest'
import { useTempoAnalysis } from '@/composables/useTempoAnalysis'
import * as tempoApi from '@/api/tempo'

describe('useTempoAnalysis Composable (S173)', () => {
  beforeEach(() => {
    vi.restoreAllMocks()
  })

  it('runs analysis and updates summary on completion', async () => {
    const mockSummary: tempoApi.BpmAnalysisBatchSummary = {
      total: 10,
      analyzed: 8,
      skipped: 2,
      low_confidence: 0,
      failed: 0,
    }

    vi.spyOn(tempoApi, 'analyzeLibraryBpm').mockResolvedValue(mockSummary)
    vi.spyOn(tempoApi, 'listenBpmProgress').mockResolvedValue(() => {})

    const tempo = useTempoAnalysis()
    await tempo.startAnalysis()

    expect(tempoApi.analyzeLibraryBpm).toHaveBeenCalledWith({
      only_missing: true,
      confidence_threshold: 0.4,
      force: false,
      track_ids: undefined,
    })
    expect(tempo.lastSummary.value).toEqual(mockSummary)
    expect(tempo.isAnalyzing.value).toBe(false)
  })
})
