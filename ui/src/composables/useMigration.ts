/**
 * Migration Composable - Sprint 6
 * Manages migration state and backend integration
 */
import { parseSqliteUtc } from '@/utils/statusTelemetry'
import { formatActionError } from './useActionError'
import { ref, reactive, computed, getCurrentInstance, onUnmounted } from 'vue';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { TauriEvents } from '@/api/tauri';
import {
    getMigrationHistory,
    getMigrationDetails,
    getMigrationItemsByStatus,
    getMigrationItemsPage,
    getMigrationItemSummary,
    getMigrationDestinations,
    getMigrationCapabilities,
    previewMigration,
    cancelMigrationPreview,
    startMigration,
    cancelMigration,
    retryFailedItems,
    deleteMigration,
    getMigrationTemplates,
    saveMigrationTemplate,
    deleteMigrationTemplate,
    useMigrationTemplate,
    searchDestinationTrack,
    manualMatchItem,
    runMigrationAudit,
    type MigrationReport
} from '../api/migration';
import type {
    MigrationJob,
    MigrationItem,
    MigrationItemSummary,
    MigrationTemplate,
    MigrationTemplateScheduleInput,
    MigrationOptions,
    MigrationPreviewProgress,
    MigrationPreviewResult,
    MigrationProgress,
    MigrationDestinationCapability,
    DestinationTrackMatch
} from '../api/types';

/** Jobs read per history page (M-28). */
const HISTORY_PAGE_SIZE = 50;
/** Items read per details modal section page (M-28). */
const DETAILS_PAGE_SIZE = 100;

export function useMigration() {
    // Loading states
    const isLoading = ref(false);
    const isStartingMigration = ref(false);
    const isPreviewing = ref(false);

    // Migration history
    const history = ref<MigrationJob[]>([]);
    /** Motivo del último start_migration que falló (M-13). */
    const startError = ref<string | null>(null);
    const selectedJob = ref<MigrationJob | null>(null);
    const selectedJobItems = ref<MigrationItem[]>([]);
    const selectedJobSummary = ref<MigrationItemSummary | null>(null);
    const selectedJobFailedItems = ref<MigrationItem[]>([]);
    const selectedJobFailedHasMore = ref(false);
    const selectedJobFailedLoaded = ref(false);
    const selectedJobSkippedItems = ref<MigrationItem[]>([]);
    const selectedJobSkippedHasMore = ref(false);
    const selectedJobSkippedLoaded = ref(false);
    const selectedJobManualMatchedItems = ref<MigrationItem[]>([]);
    const selectedJobManualMatchedHasMore = ref(false);
    let jobDetailsSeq = 0;

    const historyHasMore = ref(false);
    const isLoadingTemplates = ref(false);

    // Templates
    const templates = ref<MigrationTemplate[]>([]);

    // Current migration
    const currentJobId = ref<string | null>(null);
    const previewResult = ref<MigrationPreviewResult | null>(null);
    // #863: live counters of the dry run in flight (null while none runs).
    const previewProgress = ref<MigrationPreviewProgress | null>(null);
    // Why the last dry run failed, as the backend reported it (#863).
    const previewFailure = ref<string | null>(null);
    const progress = reactive<MigrationProgress>({
        job_id: '',
        current_item: 0,
        total_items: 0,
        current_track: '',
        status: 'idle',
        completed_count: 0,
        failed_count: 0,
        skipped_count: 0,
        percent: 0,
        speed: 0,
        eta: '',
        current_action: '',
        current_kind: undefined
    });

    // Manual matching
    const isSearching = ref(false);
    /** X-14: why the last manual search failed; never shown as "no results". */
    const searchError = ref<string | null>(null);
    let searchSequence = 0;
    const searchResults = ref<DestinationTrackMatch[]>([]);

    // Destination services the backend engine supports (data-driven list)
    const supportedDestinations = ref<string[]>([]);

    // Capability matrix destination x collection (M00): what the engine
    // declares per destination; the wizard offers only what is declared.
    const capabilities = ref<MigrationDestinationCapability[]>([]);

    // Event listener cleanup
    let progressUnlisten: UnlistenFn | null = null;
    let previewProgressUnlisten: UnlistenFn | null = null;

    // Default options
    const defaultOptions: MigrationOptions = {
        match_threshold: 0.80,
        skip_unmatched: true,
        create_playlists: true,
        merge_existing: false,
        download_matched: true
    };

    // ========================
    // LOAD DATA
    // ========================

    function rehookRunningJobIfAny(): MigrationJob | null {
        const running = history.value.find(j => j.status === 'running' || j.status === 'pending');
        // Live events are newer than the stored counters of the same job.
        if (running && progress.job_id === running.id && progress.status === 'running' && progress.total_items > 0) {
            return running;
        }
        if (running) {
            currentJobId.value = running.id;
            progress.job_id = running.id;
            progress.total_items = running.total_items;
            progress.completed_count = running.completed_items;
            progress.failed_count = running.failed_items;
            progress.skipped_count = running.skipped_items;
            progress.current_item = running.completed_items + running.failed_items + running.skipped_items;
            progress.status = running.status as MigrationProgress['status'];
            progress.percent = running.total_items > 0
                ? Math.round((progress.current_item / running.total_items) * 100)
                : 0;
            progress.current_action = `Migrating tracks (${progress.current_item}/${running.total_items})...`;
            return running;
        }
        return null;
    }

    function getActiveRunningJob(): MigrationJob | null {
        return history.value.find(j => j.status === 'running' || j.status === 'pending') ?? null;
    }

    async function loadHistory(limit?: number): Promise<void> {
        isLoading.value = true;
        try {
            // A refresh keeps the older pages the user already opened.
            const wanted = limit ?? Math.max(HISTORY_PAGE_SIZE, history.value.length);
            // One row past the window tells whether older jobs really exist.
            const rows = await getMigrationHistory(wanted + 1);
            history.value = rows.slice(0, wanted);
            historyHasMore.value = rows.length > wanted;
            rehookRunningJobIfAny();
        } catch (e) {
            console.error('Failed to load migration history:', e);
        } finally {
            isLoading.value = false;
        }
    }

    /** M-28: append the next page of older jobs. */
    async function loadOlderHistory(): Promise<void> {
        if (isLoading.value) return;
        isLoading.value = true;
        try {
            const rows = await getMigrationHistory(HISTORY_PAGE_SIZE + 1, history.value.length);
            const older = rows.slice(0, HISTORY_PAGE_SIZE);
            const known = new Set(history.value.map(job => job.id));
            history.value = [...history.value, ...older.filter(job => !known.has(job.id))];
            historyHasMore.value = rows.length > HISTORY_PAGE_SIZE;
        } catch (e) {
            console.error('Failed to load older migrations:', e);
        } finally {
            isLoading.value = false;
        }
    }

    async function loadTemplates(): Promise<void> {
        isLoadingTemplates.value = true;
        try {
            templates.value = await getMigrationTemplates();
        } catch (e) {
            console.error('Failed to load templates:', e);
        } finally {
            isLoadingTemplates.value = false;
        }
    }

    /** Load the destination services the migration engine supports. */
    async function loadSupportedDestinations(): Promise<void> {
        try {
            supportedDestinations.value = await getMigrationDestinations();
        } catch (e) {
            console.error('Failed to load migration destinations:', e);
            supportedDestinations.value = [];
        }
    }

    /** Load the capability matrix the wizard gates its offering on (M00). */
    async function loadCapabilities(): Promise<void> {
        try {
            capabilities.value = await getMigrationCapabilities();
        } catch (e) {
            console.error('Failed to load migration capabilities:', e);
            // An undeclared engine offers nothing: the wizard shows every
            // collection as not available until the matrix answers.
            capabilities.value = [];
        }
    }

    function mergeUniqueItems(existing: MigrationItem[], incoming: MigrationItem[]): MigrationItem[] {
        const seen = new Set(existing.map(item => item.id));
        const merged = existing.slice();
        for (const item of incoming) {
            if (!seen.has(item.id)) {
                seen.add(item.id);
                merged.push(item);
            }
        }
        return merged;
    }

    async function loadJobDetailsSection(
        jobId: string,
        section: 'failed' | 'skipped' | 'manual_matched',
        limit = DETAILS_PAGE_SIZE,
        offset = 0,
        append = false
    ): Promise<void> {
        const seq = jobDetailsSeq;
        try {
            const page = await getMigrationItemsPage(jobId, section, limit, offset);
            if (seq !== jobDetailsSeq) return;
            if (section === 'failed') {
                selectedJobFailedItems.value = append
                    ? mergeUniqueItems(selectedJobFailedItems.value, page.items)
                    : page.items;
                selectedJobFailedHasMore.value = page.has_more;
                selectedJobFailedLoaded.value = true;
                if (selectedJobSummary.value) {
                    selectedJobSummary.value = { ...selectedJobSummary.value, failed: page.total };
                }
            } else if (section === 'skipped') {
                selectedJobSkippedItems.value = append
                    ? mergeUniqueItems(selectedJobSkippedItems.value, page.items)
                    : page.items;
                selectedJobSkippedHasMore.value = page.has_more;
                selectedJobSkippedLoaded.value = true;
                if (selectedJobSummary.value) {
                    selectedJobSummary.value = { ...selectedJobSummary.value, skipped: page.total };
                }
            } else {
                selectedJobManualMatchedItems.value = append
                    ? mergeUniqueItems(selectedJobManualMatchedItems.value, page.items)
                    : page.items;
                selectedJobManualMatchedHasMore.value = page.has_more;
                if (selectedJobSummary.value) {
                    selectedJobSummary.value = { ...selectedJobSummary.value, manual_matched: page.total };
                }
            }
        } catch (e) {
            console.error(`Failed to load ${section} job items:`, e);
        }
    }

    async function loadJobDetails(
        jobId: string,
        options?: { expandFailed?: boolean; expandSkipped?: boolean; limit?: number }
    ): Promise<void> {
        const seq = ++jobDetailsSeq;
        const pageLimit = Math.min(Math.max(options?.limit ?? DETAILS_PAGE_SIZE, DETAILS_PAGE_SIZE), 500);
        selectedJobItems.value = [];
        selectedJobSummary.value = null;
        selectedJobFailedItems.value = [];
        selectedJobFailedHasMore.value = false;
        selectedJobFailedLoaded.value = false;
        selectedJobSkippedItems.value = [];
        selectedJobSkippedHasMore.value = false;
        selectedJobSkippedLoaded.value = false;
        selectedJobManualMatchedItems.value = [];
        selectedJobManualMatchedHasMore.value = false;
        try {
            const [job, summary] = await Promise.all([
                getMigrationDetails(jobId),
                getMigrationItemSummary(jobId),
            ]);
            if (seq !== jobDetailsSeq) return;
            selectedJob.value = job;
            selectedJobSummary.value = summary;

            const sectionLoads: Promise<void>[] = [];
            if (summary.manual_matched > 0) {
                sectionLoads.push(loadJobDetailsSection(jobId, 'manual_matched', pageLimit, 0, false));
            }
            if (options?.expandFailed && summary.failed > 0) {
                sectionLoads.push(loadJobDetailsSection(jobId, 'failed', pageLimit, 0, false));
            }
            if (options?.expandSkipped && summary.skipped > 0) {
                sectionLoads.push(loadJobDetailsSection(jobId, 'skipped', pageLimit, 0, false));
            }
            if (sectionLoads.length > 0) {
                await Promise.all(sectionLoads);
            }
        } catch (e) {
            console.error('Failed to load job details:', e);
        }
    }

    async function refreshJobDetails(
        jobId: string,
        options: { failedExpanded: boolean; skippedExpanded: boolean; limit: number }
    ): Promise<void> {
        const seq = ++jobDetailsSeq;
        const pageLimit = Math.min(Math.max(options.limit, DETAILS_PAGE_SIZE), 500);
        try {
            const summary = await getMigrationItemSummary(jobId);
            if (seq !== jobDetailsSeq) return;
            selectedJobSummary.value = summary;

            const sectionLoads: Promise<void>[] = [];
            if (summary.manual_matched > 0) {
                sectionLoads.push(loadJobDetailsSection(jobId, 'manual_matched', pageLimit, 0, false));
            } else {
                selectedJobManualMatchedItems.value = [];
                selectedJobManualMatchedHasMore.value = false;
            }

            if (options.failedExpanded) {
                if (summary.failed > 0) {
                    sectionLoads.push(loadJobDetailsSection(jobId, 'failed', pageLimit, 0, false));
                } else {
                    selectedJobFailedItems.value = [];
                    selectedJobFailedHasMore.value = false;
                    selectedJobFailedLoaded.value = true;
                }
            } else {
                selectedJobFailedItems.value = [];
                selectedJobFailedHasMore.value = false;
                selectedJobFailedLoaded.value = false;
            }

            if (options.skippedExpanded) {
                if (summary.skipped > 0) {
                    sectionLoads.push(loadJobDetailsSection(jobId, 'skipped', pageLimit, 0, false));
                } else {
                    selectedJobSkippedItems.value = [];
                    selectedJobSkippedHasMore.value = false;
                    selectedJobSkippedLoaded.value = true;
                }
            } else {
                selectedJobSkippedItems.value = [];
                selectedJobSkippedHasMore.value = false;
                selectedJobSkippedLoaded.value = false;
            }

            if (sectionLoads.length > 0) {
                await Promise.all(sectionLoads);
            }
        } catch (e) {
            console.error('Failed to refresh job details:', e);
        }
    }

    async function loadJobItemsByStatus(
        jobId: string,
        status?: string,
        limit?: number,
        offset?: number
    ): Promise<void> {
        try {
            selectedJobItems.value = await getMigrationItemsByStatus(jobId, status, limit, offset);
        } catch (e) {
            console.error('Failed to load job items:', e);
        }
    }

    // ========================
    // MIGRATION EXECUTION
    // ========================

    /** Dry run in flight, so it can be cancelled or superseded (M-15). */
    let activePreviewId: string | null = null;
    let previewSequence = 0;

    /** Ask the backend to stop the dry run in flight, if any. */
    async function cancelPreview(): Promise<void> {
        const id = activePreviewId;
        if (!id) return;
        activePreviewId = null;
        try {
            await cancelMigrationPreview(id);
        } catch (e) {
            console.error('Failed to cancel the migration preview:', e);
        }
    }

    async function preview(
        sourceService: string,
        destinationService: string,
        playlistIds?: string[],
        options: MigrationOptions = defaultOptions,
        sourceAccountId?: number | null,
        destinationAccountId?: number | null,
        collections?: string[]
    ): Promise<MigrationPreviewResult | null> {
        void cancelPreview();
        const sequence = ++previewSequence;
        const id = `migration-dry-run-${Date.now()}-${sequence}`;
        activePreviewId = id;
        isPreviewing.value = true;
        previewProgress.value = null;
        previewFailure.value = null;
        try {
            const result = await previewMigration(
                sourceService,
                destinationService,
                playlistIds,
                options,
                sourceAccountId,
                destinationAccountId,
                collections,
                id
            );
            // A superseded dry run must not overwrite the newer one.
            if (sequence !== previewSequence) return null;
            previewResult.value = result;
            return result;
        } catch (e) {
            if (sequence !== previewSequence) return null;
            console.error('Failed to preview migration:', e);
            previewFailure.value = formatActionError(e);
            return null;
        } finally {
            if (sequence === previewSequence) {
                activePreviewId = null;
                isPreviewing.value = false;
                previewProgress.value = null;
            }
        }
    }

    /**
     * Clear the counters of the previous job. A new migration starts from zero
     * real numbers instead of showing the previous job's totals until the engine
     * reports its first item.
     */
    function resetProgress(): void {
        progress.job_id = '';
        progress.current_item = 0;
        progress.total_items = 0;
        progress.current_track = '';
        progress.current_action = '';
        progress.current_kind = undefined;
        progress.completed_count = 0;
        progress.failed_count = 0;
        progress.skipped_count = 0;
        progress.preexisting_count = undefined;
        progress.percent = 0;
        progress.speed = 0;
        progress.eta = '';
        progress.status = 'running';
    }

    async function start(
        sourceService: string,
        destinationService: string,
        playlistIds?: string[],
        options: MigrationOptions = defaultOptions,
        sourceAccountId?: number | null,
        destinationAccountId?: number | null,
        collections?: string[]
    ): Promise<string | null> {
        isStartingMigration.value = true;
        startError.value = null;
        resetProgress();
        try {
            const jobId = await startMigration(
                sourceService,
                destinationService,
                playlistIds,
                options,
                sourceAccountId,
                destinationAccountId,
                collections
            );
            currentJobId.value = jobId;
            // start_migration resolves only when the job is over: from here on
            // every number and status comes from the migration-progress events,
            // so the resolved id must not overwrite the terminal status they
            // already reported.
            if (!progress.job_id) {
                progress.job_id = jobId;
            }
            return jobId;
        } catch (e) {
            console.error('Failed to start migration:', e);
            // M-13: el motivo del backend llega a la interfaz.
            startError.value = String((e as { message?: string })?.message ?? e);
            return null;
        } finally {
            isStartingMigration.value = false;
        }
    }

    async function cancel(): Promise<boolean> {
        // start_migration resolves only after the whole job is processed, so while
        // the job runs the real id is the one its migration-progress events
        // carry. currentJobId still points at the PREVIOUS job until this one
        // resolves, so cancelling must never fall back to it: cancel_migration
        // only touches rows whose status is 'running' and would silently leave
        // the running job untouched.
        const jobId = progress.job_id;
        if (!jobId) return false;
        try {
            await cancelMigration(jobId);
            progress.status = 'cancelled';
            return true;
        } catch (e) {
            console.error('Failed to cancel migration:', e);
            return false;
        }
    }

    /** M-09: devuelve cuántas filas vuelven a intentarse; el error sube con su motivo. */
    async function retryFailed(jobId: string): Promise<number> {
        try {
            return await retryFailedItems(jobId);
        } finally {
            await loadHistory();
        }
    }

    /** M-10: el error del backend (p. ej. un job en marcha) sube con su motivo. */
    async function deleteJob(jobId: string): Promise<void> {
        await deleteMigration(jobId);
        await loadHistory();
    }

    // ========================
    // TEMPLATES
    // ========================

    async function saveTemplate(
        name: string,
        description: string | null,
        sourceService: string,
        destinationService: string,
        options: MigrationOptions = defaultOptions,
        schedule?: MigrationTemplateScheduleInput
    ): Promise<boolean> {
        try {
            await saveMigrationTemplate(name, description, sourceService, destinationService, options, schedule);
            await loadTemplates();
            return true;
        } catch (e) {
            console.error('Failed to save template:', e);
            return false;
        }
    }

    async function deleteTemplate(templateId: number): Promise<boolean> {
        try {
            await deleteMigrationTemplate(templateId);
            await loadTemplates();
            return true;
        } catch (e) {
            console.error('Failed to delete template:', e);
            return false;
        }
    }

    async function getTemplateDetails(templateId: number): Promise<MigrationTemplate | null> {
        try {
            return await useMigrationTemplate(templateId);
        } catch (e) {
            console.error('Failed to get template:', e);
            return null;
        }
    }

    // ========================
    // MANUAL MATCHING
    // ========================

    /** Forget results, failure and any search still in flight. */
    function resetSearch(): void {
        searchSequence++;
        searchResults.value = [];
        searchError.value = null;
        isSearching.value = false;
    }

    async function searchTracks(service: string, query: string, accountId?: number | null): Promise<void> {
        // X-14: results of an earlier query never stay on screen.
        resetSearch();
        if (!query.trim()) return;
        const sequence = searchSequence;
        isSearching.value = true;
        try {
            const results = await searchDestinationTrack(service, query, accountId);
            if (sequence === searchSequence) searchResults.value = results;
        } catch (e) {
            console.error('Failed to search tracks:', e);
            if (sequence === searchSequence) {
                searchError.value = String((e as { message?: string })?.message ?? e);
            }
        } finally {
            if (sequence === searchSequence) isSearching.value = false;
        }
    }

    async function matchItem(itemId: number, destTrackId: string): Promise<boolean> {
        try {
            await manualMatchItem(itemId, destTrackId);
            return true;
        } catch (e) {
            console.error('Failed to match item:', e);
            return false;
        }
    }

    // ========================
    // EVENT LISTENER
    // ========================

    async function setupProgressListener(): Promise<void> {
        // Clean up previous listener to prevent duplicate subscriptions
        cleanup();

        if (getCurrentInstance()) {
            onUnmounted(() => {
                cleanup();
            });
        }

        previewProgressUnlisten = await listen<MigrationPreviewProgress>(TauriEvents.MIGRATION_PREVIEW_PROGRESS, (event) => {
            // A late event of a finished dry run must not resurrect the bar.
            if (isPreviewing.value) {
                previewProgress.value = event.payload;
            }
        });

        progressUnlisten = await listen<MigrationProgress>(TauriEvents.MIGRATION_PROGRESS, (event) => {
            const p = event.payload;
            progress.job_id = p.job_id;
            progress.current_item = p.current_item;
            progress.total_items = p.total_items;
            progress.current_track = p.current_track;
            progress.status = p.status;
            progress.completed_count = p.completed_count;
            progress.failed_count = p.failed_count;
            progress.skipped_count = p.skipped_count;
            progress.percent = p.percent;
            progress.speed = p.speed;
            progress.eta = p.eta;
            progress.current_action = p.current_action;
            progress.current_kind = p.current_kind;
            if (typeof p.preexisting_count === 'number') progress.preexisting_count = p.preexisting_count;

            // Refresh history when the job reaches a terminal state
            // M-08: un reanudado que falla también cierra el trabajo.
            if (p.status === 'completed' || p.status === 'cancelled' || p.status === 'failed') {
                loadHistory();
            }
        });
    }

    function cleanup(): void {
        if (progressUnlisten) {
            progressUnlisten();
            progressUnlisten = null;
        }
        if (previewProgressUnlisten) {
            previewProgressUnlisten();
            previewProgressUnlisten = null;
        }
    }

    // ========================
    // HELPERS
    // ========================

    function formatHistoryItem(job: MigrationJob) {
        const successRate = job.total_items > 0
            ? Math.round((job.completed_items / job.total_items) * 100)
            : 0;
        return {
            id: job.id,
            date: parseSqliteUtc(job.created_at)?.toLocaleString() ?? job.created_at,
            source: job.source_service,
            dest: job.destination_service,
            source_account_id: job.source_account_id,
            destination_account_id: job.destination_account_id,
            status: job.status,
            successRate,
            successCount: job.completed_items,
            totalCount: job.total_items,
            failedCount: job.failed_items,
            skippedCount: job.skipped_items,
            // M-07: el motivo del fallo del trabajo, antes nunca se mostraba.
            errorMessage: job.error_message ?? null
        };
    }

    // Auto-cleanup on unmount if composable is initialized in an active Vue component
    if (getCurrentInstance()) {
        onUnmounted(() => {
            cleanup();
        });
    }

    // Migration schema/state audit (IN-5: exposed backend capability)
    const migrationAudit = ref<MigrationReport | null>(null);
    const isRunningAudit = ref(false);
    const auditError = ref<string | null>(null);

    /** Run the migration schema/state audit shown in MigrationView. */
    async function runAudit(): Promise<MigrationReport | null> {
        if (isRunningAudit.value) return null;
        isRunningAudit.value = true;
        auditError.value = null;
        try {
            migrationAudit.value = await runMigrationAudit();
            return migrationAudit.value;
        } catch (err) {
            auditError.value = formatActionError(err, 'Could not check migration database.');
            throw err;
        } finally {
            isRunningAudit.value = false;
        }
    }

    return {
        // State
        migrationAudit,
        isRunningAudit,
        auditError,
        isStartingMigration,
        isPreviewing,
        isSearching,
        history,
        templates,
        selectedJob,
        selectedJobItems,
        selectedJobSummary,
        selectedJobFailedItems,
        selectedJobFailedHasMore,
        selectedJobFailedLoaded,
        selectedJobSkippedItems,
        selectedJobSkippedHasMore,
        selectedJobSkippedLoaded,
        selectedJobManualMatchedItems,
        selectedJobManualMatchedHasMore,
        currentJobId,
        previewResult,
        previewProgress,
        previewFailure,
        progress,
        searchResults,
        searchError,
        historyHasMore,
        isLoading,
        isLoadingTemplates,
        supportedDestinations,
        capabilities,
        defaultOptions,

        // Actions
        runAudit,
        loadHistory,
        loadOlderHistory,
        loadTemplates,
        loadSupportedDestinations,
        loadCapabilities,
        loadJobDetails,
        loadJobDetailsSection,
        refreshJobDetails,
        loadJobItemsByStatus,
        preview,
        cancelPreview,
        start,
        cancel,
        retryFailed,
        startError,
        deleteJob,
        saveTemplate,
        deleteTemplate,
        getTemplateDetails,
        searchTracks,
        resetSearch,
        matchItem,
        setupProgressListener,
        cleanup,
        formatHistoryItem,
        rehookRunningJobIfAny,
        getActiveRunningJob
    };
}
