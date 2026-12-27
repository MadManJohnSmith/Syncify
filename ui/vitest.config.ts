import { defineConfig } from 'vitest/config';
import vue from '@vitejs/plugin-vue';
import path from 'path';

const NODE_SPEC_PATTERNS = [
    'src/__tests__/actions/**/*.spec.ts',
    'src/__tests__/api/**/*.spec.ts',
    'src/__tests__/lint/**/*.spec.ts',
    'src/__tests__/styles/designTokens.spec.ts',
    'src/__tests__/styles/themeContrast.spec.ts',
    'src/styles/__tests__/renderLiteShadows.spec.ts',
    'src/utils/__tests__/eqPresets.spec.ts',
    'src/utils/__tests__/lrcParser.spec.ts',
    'src/utils/__tests__/lyricsVersionChoice.spec.ts',
    'src/utils/__tests__/statusTelemetry.test.ts',
    'src/__tests__/design/scopedGlobalSelectors.spec.ts',
    'src/__tests__/router/KeepAliveScoping.spec.ts',
    'src/__tests__/views/BatchSelectionOverlay.spec.ts',
    'src/__tests__/composables/libraryPlayFromHere.spec.ts',
    'src/__tests__/composables/playerPlaybackStatus.spec.ts',
    'src/__tests__/composables/useAccountsStatus.spec.ts',
    'src/__tests__/composables/useAsyncState.spec.ts',
    'src/__tests__/composables/useDownloadSettings.spec.ts',
    'src/__tests__/composables/useDownloadSettingsInflight.spec.ts',
    'src/__tests__/composables/useEnrichmentProgress.spec.ts',
    'src/__tests__/composables/useEntityActionsRadio.spec.ts',
    'src/__tests__/composables/useGlobalTasksProgress.spec.ts',
    'src/__tests__/composables/useLiveAnnouncer.spec.ts',
    'src/__tests__/composables/usePagedQueryCache.spec.ts',
    'src/__tests__/composables/useToast.spec.ts',
    'src/__tests__/composables/useToastMasterSwitch.spec.ts',
    'src/__tests__/composables/useTrackBrowser.spec.ts',
    'src/__tests__/utils/albumTrackCount.spec.ts',
    'src/__tests__/utils/artGradient.spec.ts',
    'src/__tests__/utils/colorContrast.spec.ts',
    'src/__tests__/utils/diagnosticReport.spec.ts',
    'src/__tests__/utils/downloadProgress.spec.ts',
    'src/__tests__/utils/downloadRow.spec.ts',
    'src/__tests__/utils/lyricsType.spec.ts',
    'src/__tests__/utils/lyricsWp15.spec.ts',
    'src/__tests__/utils/materialSymbols.spec.ts',
    'src/__tests__/utils/noEmoji.spec.ts',
    'src/__tests__/utils/parseSqliteUtc.spec.ts',
    'src/__tests__/utils/playFailure.spec.ts',
    'src/__tests__/utils/rangeSelection.spec.ts',
    'src/__tests__/utils/scrollMemory.spec.ts',
    'src/__tests__/utils/searchText.spec.ts',
    'src/__tests__/utils/serviceConnection.spec.ts',
    'src/__tests__/utils/serviceLogos.spec.ts',
    'src/__tests__/utils/smartPlaylistRules.spec.ts',
    'src/__tests__/utils/trackRowState.spec.ts',
];

export default defineConfig({
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    plugins: [vue() as any],
    resolve: {
        alias: {
            '@': path.resolve(__dirname, 'src'),
        },
    },
    test: {
        globals: true,
        setupFiles: ['./src/__tests__/setup.ts'],
        projects: [
            {
                extends: true,
                test: {
                    name: 'node',
                    environment: 'node',
                    include: NODE_SPEC_PATTERNS,
                },
            },
            {
                extends: true,
                test: {
                    name: 'jsdom',
                    environment: 'jsdom',
                    include: ['src/**/*.spec.ts', 'src/**/*.test.ts'],
                    exclude: NODE_SPEC_PATTERNS,
                },
            },
        ],
        coverage: {
            provider: 'v8',
            reporter: ['text', 'json', 'html'],
            include: ['src/**/*.vue'],
        },
    },
});
