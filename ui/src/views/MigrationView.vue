<template>
  <div class="migrate-page h-full min-w-0 flex flex-col bg-base overflow-hidden">

    <!-- Page Header -->
    <div class="page-top">
      <PageHeader
        :icon="ICONS.nav.migrate"
        eyebrow="Sync & Transfer"
        title="Migrate"
        subtitle="Transfer your music between streaming services"
      >
        <template #actions>
          <div class="relative">
            <button @click="showRecentDropdown = !showRecentDropdown" class="btn btn--compact btn--secondary">
              <span class="material-symbols-outlined">history</span>
              Recent migrations
              <span class="material-symbols-outlined text-ink-3">expand_more</span>
            </button>
            <div v-if="showRecentDropdown" class="absolute top-full right-0 mt-1 w-64 bg-surface border border-line rounded-lg shadow-xl z-20 py-2">
              <div class="px-3 py-2 text-xs font-semibold text-ink-2 uppercase tracking-wide">Recent</div>
              <template v-if="recentMigrations.length > 0">
                <button
                  v-for="item in recentMigrations"
                  :key="item.id"
                  @click="openMigrationDetails(item)"
                  class="w-full px-4 py-2.5 text-left text-sm hover:bg-elevated transition-colors flex items-center gap-3"
                >
                  <span class="text-ink-2">{{ item.source }} → {{ item.dest }}</span>
                  <span class="ml-auto text-xs text-ink-2">{{ item.date }}</span>
                </button>
              </template>
              <div v-else class="px-4 py-2.5 text-sm text-ink-2">No migrations yet</div>
            </div>
          </div>

          <button @click="scrollToTemplates" title="View reusable transfer presets" class="btn btn--compact btn--secondary">
            <span class="material-symbols-outlined">bookmark</span>
            Saved presets
          </button>

          <button
            @click="runSchemaAudit"
            :disabled="migration.isRunningAudit.value"
            data-testid="schema-audit-btn"
            title="Check the migration database tables and list accounts flagged with invalid credentials"
            class="btn btn--compact btn--secondary"
          >
            <span :class="['material-symbols-outlined', migration.isRunningAudit.value && 'animate-spin']">{{ migration.isRunningAudit.value ? 'progress_activity' : 'fact_check' }}</span>
            Database check
          </button>
        </template>
      </PageHeader>
    </div>

    <div v-if="migration.auditError.value" class="page-body shrink-0" data-testid="schema-audit-error">
      <ErrorMessage
        title="Could not check migration database"
        :message="migration.auditError.value"
        retry-label="Retry"
        retry-testid="retry-schema-audit"
        @retry="runSchemaAudit"
      />
    </div>
    <div v-else-if="migration.migrationAudit.value" class="page-body shrink-0">
      <div class="rounded-xl border fluid-card-pad text-sm" :class="migration.migrationAudit.value.schema_ok ? 'border-ok/30 bg-ok/10 text-ok' : 'border-error/30 bg-error/10 text-error'">
              <div class="flex items-center justify-between">
                <div class="flex items-center gap-2 font-semibold">
                  <span class="material-symbols-outlined text-[20px]">{{ migration.migrationAudit.value.schema_ok ? 'check_circle' : 'error' }}</span>
                  <span>{{ migration.migrationAudit.value.schema_ok ? 'Database is healthy and ready for migrations' : 'Database issues detected' }}</span>
                </div>
                <span class="text-xs font-mono">v{{ migration.migrationAudit.value.schema_version }}</span>
              </div>
              <p class="mt-1 text-xs">
                {{ migration.migrationAudit.value.schema_ok ? 'All required database tables (services, accounts, jobs, items, templates) exist. Stored credentials were not tested against the providers.' : 'Some required database tables are missing or require migration.' }}
              </p>
              <div v-if="migration.migrationAudit.value.missing_tables.length > 0" class="mt-2 text-xs font-medium">
                Missing tables: {{ migration.migrationAudit.value.missing_tables.join(', ') }}
              </div>
              <div v-if="migration.migrationAudit.value.legacy_services_detected.length > 0" class="mt-1 text-xs">
                Accounts flagged with invalid credentials: {{ migration.migrationAudit.value.legacy_services_detected.join(', ') }}
              </div>
            </div>
    </div>

    <!-- Scrollable Content -->
    <div class="page-body flex-1 min-w-0 overflow-y-auto custom-scrollbar">

      <!-- In-Flight Migration Banner (M-03 / M-04) -->
      <div
        v-if="activeInFlightJob"
        data-testid="in-flight-migration-banner"
        class="w-full mb-6 rounded-2xl border border-accent/30 bg-accent-soft p-5 shadow-sm"
      >
        <div class="flex items-center justify-between">
          <div class="flex items-center gap-3">
            <span class="material-symbols-outlined text-3xl text-accent animate-spin">sync</span>
            <div>
              <div class="flex items-center gap-2">
                <span class="font-bold text-ink">Active Migration in Progress</span>
                <span class="px-2.5 py-0.5 text-xs font-semibold rounded-full bg-accent/20 text-accent">
                  {{ realProgress.total > 0 ? `${realProgress.percent}%` : 'Waiting for total' }}
                </span>
              </div>
              <p class="text-xs text-ink-2 mt-1">
                {{ activeInFlightJob.source_service }} → {{ activeInFlightJob.destination_service }}:
                {{ realProgress.total > 0 ? `${realProgress.current} / ${realProgress.total} items` : 'Awaiting item count' }}
                <template v-if="realProgress.eta && realProgress.eta !== 'calculating...'"> · ETA: {{ realProgress.eta }}</template>
                <template v-if="realProgress.speed && realProgress.speed !== '—'"> · Speed: {{ realProgress.speed }} items/min</template>
              </p>
            </div>
          </div>
          <button
            @click="goToRunningTransfer"
            data-testid="view-running-transfer-btn"
            class="btn btn--primary btn--compact"
          >
            View Transfer
          </button>
        </div>
        <ProgressBar class="mt-3" :value="realProgress.percent" label="Active migration progress" />
      </div>

      <!-- Transfer Wizard Card -->
      <div class="transfer-wizard w-full min-w-0">
        <div class="bg-surface rounded-xl border border-line overflow-hidden">

          <!-- Assistant Mode Switch: direct service → service migration or the transfer wizard -->
          <div class="assistant-mode px-4 sm:px-8 pt-6 pb-2">
            <div role="tablist" aria-label="Assistant mode" class="view-tabs" @keydown="modeTabs.onKeydown">
              <button
                data-testid="mode-service-to-service"
                @click="setAssistantMode('service')"
                type="button"
                v-bind="modeTabs.getTabAttrs('service')"
                :disabled="transferRunning || transferStarted || svcStarted"
                class="view-tab disabled:opacity-50"
              >
                <span class="flex items-center gap-2">
                  <span class="material-symbols-outlined text-[16px]">sync_alt</span>
                  Service → Service
                </span>
              </button>
              <button
                data-testid="mode-transfer"
                @click="setAssistantMode('transfer')"
                type="button"
                v-bind="modeTabs.getTabAttrs('transfer')"
                :disabled="transferRunning || transferStarted || svcStarted"
                class="view-tab disabled:opacity-50"
              >
                <span class="flex items-center gap-2">
                  <span class="material-symbols-outlined text-[16px]">queue_music</span>
                  Transfer Wizard
                </span>
              </button>
              <button
                data-testid="mode-multi-source"
                @click="setAssistantMode('multi')"
                type="button"
                v-bind="modeTabs.getTabAttrs('multi')"
                :disabled="transferRunning || transferStarted || svcStarted"
                class="view-tab disabled:opacity-50"
              >
                <span class="flex items-center gap-2">
                  <span class="material-symbols-outlined text-[16px]">merge</span>
                  Multi-source
                </span>
              </button>
            </div>
            <p class="text-xs text-ink-2 mt-2">{{ assistantModeDescription }}</p>
          </div>

          <!-- Step Progress Indicator -->
          <div v-if="assistantMode !== 'multi'" class="step-progress px-4 sm:px-8 py-6 overflow-x-auto border-b border-line bg-lowest/60">
            <div class="flex items-center justify-between relative">
              <!-- Progress Line Background -->
              <div class="absolute top-5 left-0 right-0 h-0.5 bg-line"></div>
              <!-- Progress Line Fill -->
              <div class="absolute top-5 left-0 h-0.5 bg-accent transition-all duration-500" :style="{ width: progressWidth }"></div>

              <!-- Step Dots -->
              <div v-for="(step, index) in activeSteps" :key="step.id" class="relative z-10 flex flex-col items-center">
                <div
                  :class="[
                    'w-10 h-10 rounded-full flex items-center justify-center text-sm font-bold transition-all duration-300',
                    activeStepIndex > index ? 'bg-ok text-on-accent' :
                    activeStepIndex === index ? 'bg-accent text-on-accent ring-4 ring-accent/20' :
                    'bg-elevated text-ink-3'
                  ]"
                >
                  <span v-if="activeStepIndex > index" class="material-symbols-outlined text-[20px]">check</span>
                  <span v-else>{{ index + 1 }}</span>
                </div>
                <p :class="['text-xs font-medium mt-2 text-center', activeStepIndex === index ? 'text-accent-ink' : 'text-ink-2']">{{ step.label }}</p>
              </div>
            </div>
          </div>

          <!-- Wizard Step Content -->
          <div v-if="assistantMode === 'multi'" v-bind="modeTabs.getPanelAttrs('multi')" class="wizard-content p-8">
            <MigrationMultiSourcePanel
              :accounts="migrationAccounts"
              :statuses="serviceStatuses"
              :migration="migration"
              :supported-destinations="migration.supportedDestinations.value"
              @completed="migration.loadHistory()"
              @view-details="openMultiSourceDetails"
            />
          </div>
          <div v-else v-bind="modeTabs.getPanelAttrs(assistantMode)" class="wizard-content p-8">
            <Transition :name="stepDirection" mode="out-in">

              <!-- SERVICE → SERVICE MODE / STEP 1: Source -->
              <div v-if="assistantMode === 'service' && svcStep === 0" key="svc-source" class="wizard-step" data-testid="svc-source-step">
                <h2 class="text-2xl font-bold text-ink mb-2">Select source service</h2>
                <p class="text-ink-2 mb-8">Your saved library from this service is migrated to the destination you pick next</p>

                <div class="service-grid fluid-gap">
                  <button
                    v-for="service in sourceServices"
                    :key="service.id"
                    :data-service-id="service.id"
                    @click="selectSvcSource(service.id)"
                    :disabled="!isConnected(service.id)"
                    :class="[
                      'service-card relative fluid-panel-pad rounded-xl border-2 transition-all text-center',
                      !isConnected(service.id) ? 'disabled:opacity-50 cursor-not-allowed border-line-control bg-elevated' :
                      svcSource === service.id ? 'border-accent bg-accent-soft shadow-lg shadow-accent/10' :
                      'border-line-control hover:border-accent/50 hover:bg-elevated'
                    ]"
                  >
                    <div :class="['w-20 h-20 mx-auto rounded-2xl flex items-center justify-center mb-4 text-3xl', service.bgClass]">
                      <ServiceLogo :service="service.id" size="xl" :fallback-icon="service.icon" />
                    </div>
                    <h3 class="text-lg font-semibold text-ink mb-2">{{ service.name }}</h3>
                    <div class="flex items-center justify-center gap-2">
                      <span :class="['w-2 h-2 rounded-full', isConnected(service.id) ? 'bg-ok' : 'bg-ink-3']"></span>
                      <span :class="['text-xs font-medium', isConnected(service.id) ? 'text-ok' : 'text-ink-2']">
                        {{ isConnected(service.id) ? 'Connected' : 'Not Connected' }}
                      </span>
                    </div>
                    <!-- Selected Indicator -->
                    <div v-if="svcSource === service.id" class="absolute top-3 right-3 w-6 h-6 rounded-full bg-accent text-on-accent flex items-center justify-center">
                      <span class="material-symbols-outlined text-[16px]">check</span>
                    </div>
                  </button>
                </div>

                <label v-if="svcSource && accountsForService(svcSource).length > 1" class="block mt-4 text-sm">
                  Source account
                  <select v-model.number="svcSourceAccount" class="block w-full mt-1 rounded-lg border p-2 bg-surface" data-testid="svc-source-account">
                    <option v-for="a in accountsForService(svcSource)" :key="a.id" :value="a.id">{{ formatAccountLabel(a) }} {{ a.is_active ? '(active)' : '' }}</option>
                  </select>
                </label>
                <div v-if="sourceServices.length === 0" class="rounded-xl border border-line bg-elevated p-8 text-center">
                  <span class="material-symbols-outlined text-4xl text-ink-3 mb-2">cloud_off</span>
                  <p class="text-sm text-ink-2">No services available. Connect a music service in the Accounts tab first.</p>
                </div>
              </div>

              <!-- SERVICE → SERVICE MODE / STEP 2: Destination -->
              <div v-else-if="assistantMode === 'service' && svcStep === 1" key="svc-destination" class="wizard-step" data-testid="svc-destination-step">
                <h2 class="text-2xl font-bold text-ink mb-2">Transfer to...</h2>
                <p class="text-ink-2 mb-8">Pick one destination service — the migration engine adds every collection it supports there</p>

                <div class="service-grid fluid-gap">
                  <button
                    v-for="service in destinationChoices"
                    :key="service.id"
                    :data-service-id="service.id"
                    @click="selectSvcDestination(service.id)"
                    :disabled="!isConnected(service.id) || (service.id === svcSource && (!selectedAccountExists(service.id, svcSourceAccount) || accountsForService(service.id).length <= 1))"
                    :class="[
                      'service-card relative fluid-panel-pad rounded-xl border-2 transition-all text-center',
                      service.id === svcSource && (!selectedAccountExists(service.id, svcSourceAccount) || accountsForService(service.id).length <= 1) ? 'disabled:opacity-30 cursor-not-allowed border-line-control' :
                      !isConnected(service.id) ? 'disabled:opacity-50 cursor-not-allowed border-line-control bg-elevated' :
                      svcDestination === service.id ? 'border-accent bg-accent-soft shadow-lg shadow-accent/10' :
                      'border-line-control hover:border-accent/50 hover:bg-elevated'
                    ]"
                  >
                    <div :class="['w-20 h-20 mx-auto rounded-2xl flex items-center justify-center mb-4 text-3xl', service.bgClass]">
                      <ServiceLogo :service="service.id" size="xl" :fallback-icon="service.icon" />
                    </div>
                    <h3 class="text-lg font-semibold text-ink mb-2">{{ service.name }}</h3>
                    <div class="flex items-center justify-center gap-2">
                      <span v-if="service.id === svcSource" class="text-xs text-warn font-medium">Source</span>
                      <template v-else>
                        <span :class="['w-2 h-2 rounded-full', isConnected(service.id) ? 'bg-ok' : 'bg-ink-3']"></span>
                        <span :class="['text-xs font-medium', isConnected(service.id) ? 'text-ok' : 'text-ink-2']">
                          {{ isConnected(service.id) ? 'Connected' : 'Not Connected' }}
                        </span>
                      </template>
                    </div>
                    <!-- Selected Indicator -->
                    <div v-if="svcDestination === service.id" class="absolute top-3 right-3 w-6 h-6 rounded-full bg-accent text-on-accent flex items-center justify-center">
                      <span class="material-symbols-outlined text-[16px]">check</span>
                    </div>
                  </button>
                </div>

                <label v-if="svcDestination && accountsForService(svcDestination).length > 1" class="block mt-4 text-sm">
                  Destination account
                  <select v-model.number="svcDestinationAccount" class="block w-full mt-1 rounded-lg border p-2 bg-surface" data-testid="svc-destination-account">
                    <option v-for="a in accountsForService(svcDestination)" :key="a.id" :value="a.id">{{ formatAccountLabel(a) }} {{ a.is_active ? '(active)' : '' }}</option>
                  </select>
                </label>
                <div v-if="destinationChoices.length === 0" class="rounded-xl border border-line bg-elevated p-8 text-center">
                  <span class="material-symbols-outlined text-4xl text-ink-3 mb-2">cloud_off</span>
                  <p class="text-sm text-ink-2">No supported destination services available. The migration engine lists its destinations; connect one of them to continue.</p>
                </div>
              </div>

              <!-- SERVICE → SERVICE MODE / STEP 3: Real preview + reviewable matches -->
              <div v-else-if="assistantMode === 'service' && svcStep === 2" key="svc-review" class="wizard-step" data-testid="svc-review-step">
                <h2 class="text-2xl font-bold text-ink mb-2">Review matches</h2>
                <p class="text-ink-2 mb-6">The preview really matches your {{ getServiceName(svcSource) }} tracks against {{ getServiceName(svcDestination) }} (ISRC and metadata search) without adding anything</p>

                <!-- Preview loading -->
                <MigrationPreviewIndicator v-if="migration.isPreviewing.value" :progress="migration.previewProgress.value" @cancel="migration.cancelPreview()" />

                <!-- Preview error -->
                <div v-else-if="svcPreviewError" data-testid="svc-preview-error">
                  <ErrorMessage title="Could not build the migration preview" :message="svcPreviewError" retry-label="Retry" retry-testid="svc-retry-preview" @retry="loadServicePreview" />
                </div>

                <template v-else>
                  <!-- Summary Cards (real preview numbers) -->
                  <div v-if="previewSummary.total !== null && previewSummary.total > 0" class="grid grid-cols-1 sm:grid-cols-3 fluid-gap mb-6">
                    <div class="fluid-card-pad rounded-xl bg-accent-soft border border-accent/20">
                      <div class="flex items-center gap-3">
                        <div class="w-10 h-10 rounded-lg bg-accent-soft flex items-center justify-center">
                          <span class="material-symbols-outlined text-accent">library_music</span>
                        </div>
                        <div>
                          <p class="text-xl font-bold text-ink" data-testid="svc-preview-total">{{ previewSummary.total.toLocaleString() }}</p>
                          <p class="text-xs text-ink-2">Total Tracks</p>
                        </div>
                      </div>
                    </div>
                    <div class="fluid-card-pad rounded-xl bg-ok/5 border border-ok/20">
                      <div class="flex items-center gap-3">
                        <div class="w-10 h-10 rounded-lg bg-ok/10 flex items-center justify-center">
                          <span class="material-symbols-outlined text-ok">verified</span>
                        </div>
                        <div>
                          <p class="text-xl font-bold text-ok" data-testid="svc-preview-matched">{{ previewSummary.matched.toLocaleString() }} <span class="text-xs font-normal">({{ matchedPercent }}%)</span></p>
                          <p class="text-xs text-ink-2">Matched</p>
                        </div>
                      </div>
                    </div>
                    <div class="fluid-card-pad rounded-xl bg-warn/5 border border-warn/20">
                      <div class="flex items-center gap-3">
                        <div class="w-10 h-10 rounded-lg bg-warn/10 flex items-center justify-center">
                          <span class="material-symbols-outlined text-warn">help</span>
                        </div>
                        <div>
                          <p class="text-xl font-bold text-warn" data-testid="svc-preview-unmatched">{{ unmatchedCountDisplay.toLocaleString() }} <span class="text-xs font-normal">({{ unmatchedPercent }}%)</span></p>
                          <p class="text-xs text-ink-2">Without Match</p>
                        </div>
                      </div>
                    </div>
                  </div>

                  <!-- Honest empty source library -->
                  <div v-else-if="previewSummary.total !== null && previewSummary.total === 0" data-testid="no-tracks-found" class="rounded-xl border border-line bg-elevated p-8 text-center mb-6">
                    <span class="material-symbols-outlined text-4xl text-ink-3 mb-2">library_music</span>
                    <p class="text-sm text-ink-2">No tracks found in your {{ getServiceName(svcSource) }} library. Go to Accounts to sync your {{ getServiceName(svcSource) }} account and import your tracks into Syncify before migrating.<template v-if="serviceCollections.length > 1"> Albums, artists and playlists are counted below.</template></p>
                  </div>

                  <!-- M04 (#169): dudosos y match manual antes de empezar -->
                  <MigrationReviewPanel
                    v-if="previewSummary.total !== null && previewSummary.total > 0"
                    :active="assistantMode === 'service' && svcStep === 2"
                    :source-service="svcSource"
                    :source-account-id="svcSourceAccount"
                    :destination-service="svcDestination"
                    :destination-account-id="svcDestinationAccount"
                    :options="migration.defaultOptions"
                    @decided="applyReviewDecision"
                  />

                  <!-- Reviewable matches: real items of the last migration on this route -->
                  <div v-if="reviewItemsError" class="mb-6" data-testid="svc-review-items-error">
                    <ErrorMessage
                      title="Could not load migration review items"
                      :message="reviewItemsError"
                      retry-label="Retry"
                      retry-testid="retry-svc-review-items"
                      @retry="retryLoadReviewItems"
                    />
                  </div>
                  <div v-else-if="reviewJob" class="mb-2">
                    <p class="text-xs text-ink-2 mb-2">Matches from your last {{ reviewJob.source_service }} → {{ reviewJob.destination_service }} migration. Attach a match manually — the next migration applies your manual matches instead of re-searching.</p>
                    <div class="flex items-center gap-2 mb-4">
                      <button
                        v-for="filter in matchFilterOptions"
                        :key="filter.id"
                        @click="selectReviewFilter(filter.id)"
                        :class="[
                          'px-4 py-2 rounded-full text-sm font-medium transition-all',
                          matchFilter === filter.id ? 'bg-accent text-on-accent' : 'bg-elevated text-ink-2 hover:bg-highest'
                        ]"
                      >
                        {{ filter.label }}
                        <span v-if="filter.count > 0" class="ml-2">({{ filter.count }})</span>
                      </button>
                    </div>
                    <div class="match-preview border border-line rounded-xl overflow-hidden max-h-[300px] overflow-y-auto custom-scrollbar">
                      <div
                        v-for="item in visibleReviewItems"
                        :key="item.id"
                        data-testid="svc-review-item-row"
                        class="match-row flex items-center gap-4 px-4 py-3 border-b border-line last:border-0 hover:bg-elevated"
                      >
                        <div class="flex items-center gap-3 flex-1 min-w-0">
                          <div class="w-10 h-10 rounded-lg shrink-0 flex items-center justify-center bg-accent-soft text-accent-ink border border-accent/30">
                            <span class="material-symbols-outlined text-lg">music_note</span>
                          </div>
                          <div class="min-w-0">
                            <p class="text-sm font-medium text-ink truncate">
                              {{ item.source_track_title }}
                              <AppBadge v-if="item.kind === 'album' || item.kind === 'artist'" tone="accent" class="ml-1 align-middle">{{ item.kind }}</AppBadge>
                            </p>
                            <p v-if="item.kind !== 'artist'" class="text-xs text-ink-2 truncate">{{ item.source_track_artist }}</p>
                          </div>
                        </div>
                        <div class="flex items-center gap-2 shrink-0">
                          <span v-if="item.status === 'matched' && item.match_method === 'manual'" class="match-confidence px-2 py-1 rounded-full text-xs font-bold bg-warn/10 text-warn">
                            Matched, not written yet
                          </span>
                          <span v-else-if="item.destination_track_id" class="match-confidence px-2 py-1 rounded-full text-xs font-bold bg-ok/10 text-ok">
                            Matched<template v-if="item.match_confidence !== null"> {{ Math.round(item.match_confidence * 100) }}%</template>
                          </span>
                          <span v-else-if="item.status === 'skipped'" class="match-confidence px-2 py-1 rounded-full text-xs font-bold bg-warn/10 text-warn">
                            No match found
                          </span>
                          <span v-else-if="item.status === 'failed'" class="match-confidence px-2 py-1 rounded-full text-xs font-bold bg-error/10 text-error">
                            Failed
                          </span>
                          <span v-else class="match-confidence px-2 py-1 rounded-full text-xs font-bold bg-elevated text-ink-2">
                            {{ item.status }}
                          </span>
                          <button
                            v-if="reviewJob.destination_account_id !== null && !item.destination_track_id && (item.status === 'skipped' || item.status === 'failed') && item.kind !== 'album' && item.kind !== 'artist'"
                            @click="openManualMatch(item, reviewJob.destination_service)"
                            class="btn btn--secondary btn--compact"
                          >
                            Search Manually
                          </button>
                        </div>
                      </div>
                    </div>
                    <button
                      v-if="reviewTotal > visibleReviewCount"
                      @click="showMoreReviewItems"
                      class="mt-2 text-sm text-accent hover:text-accent-hover font-medium"
                    >
                      Show more ({{ reviewTotal - visibleReviewCount }} remaining)
                    </button>
                  </div>

                  <!-- Honest note when there is no previous migration on this route -->
                  <div v-else class="rounded-xl border border-line bg-elevated p-6 mb-6">
                    <p class="text-sm text-ink-2">This will be the first migration from {{ getServiceName(svcSource) }} to {{ getServiceName(svcDestination) }}. Track-level matches are recorded as the transfer runs.</p>
                  </div>
                </template>

                <p class="text-sm text-ink-2 mb-4" data-testid="svc-collections">
                  Collections to transfer: {{ serviceCollections.join(', ') }}.
                </p>

                <!-- M03b (#424): paginated, cancellable preview + preflight gate -->
                <MigrationPreviewPanel
                  :source-service="svcSource"
                  :source-account-id="svcSourceAccount"
                  :destinations="servicePreviewDestinations"
                  :collections="serviceCollections"
                  :options="{ ...migration.defaultOptions, create_playlists: serviceCollections.includes('playlists') }"
                  @preflight="onServicePreflight"
                />

                <!-- Skip Toggle -->
                <div class="flex items-center gap-3 mt-4 pt-4 border-t border-line">
                  <button
                    @click="svcSkipNotFound = !svcSkipNotFound"
                    data-testid="svc-skip-not-found-toggle"
                    class="inline-flex min-h-8 min-w-8 items-center justify-center rounded transition-colors hover:bg-elevated"
                  >
                    <span :class="['w-5 h-5 rounded border-2 flex items-center justify-center transition-colors', svcSkipNotFound ? 'bg-accent border-accent text-on-accent' : 'border-line-strong']">
                      <span v-if="svcSkipNotFound" class="material-symbols-outlined text-[14px]">check</span>
                    </span>
                  </button>
                  <span class="text-sm text-ink-2">Skip all tracks with no match found<template v-if="unmatchedCountDisplay > 0"> ({{ unmatchedCountDisplay }} tracks)</template></span>
                </div>
              </div>

              <!-- SERVICE → SERVICE MODE / STEP 4: Transfer with real progress -->
              <div v-else-if="assistantMode === 'service' && svcStep === 3" key="svc-transfer" class="wizard-step">
                <!-- M-03: la misma puerta que el asistente: vista previa vigente del
                     par y confirmación explícita antes de escribir en el destino. -->
                <div v-if="!svcStarted" class="mx-4 sm:mx-8 mt-5 rounded-xl border border-warn/40 bg-warn/5 p-4 text-sm text-ink" data-testid="svc-safety-review">
                  <p class="font-semibold">Destination review · no changes made yet</p>
                  <p class="mt-2">Source: {{ getServiceName(svcSource) }} · account {{ svcSourceAccount ?? 'service-wide' }}</p>
                  <p class="mt-1">
                    Destination: {{ getServiceName(svcDestination) }} · account {{ svcDestinationAccount ?? 'default' }}
                    · {{ svcPreviewedPairMatches ? `${previewSummary.total ?? 0} items previewed` : 'not previewed' }}
                  </p>
                  <label class="mt-3 flex items-start gap-2 cursor-pointer">
                    <input v-model="svcConfirmed" type="checkbox" data-testid="svc-confirm-transfer" class="mt-1" :disabled="!svcPreviewedPairMatches">
                    <span>I confirm writing to this specific {{ getServiceName(svcDestination) }} destination account {{ svcDestinationAccount ?? 'default' }} after reviewing its preview.</span>
                  </label>
                </div>
                <MigrationTransferPanel
                  :started="svcStarted"
                  :complete="svcComplete"
                  :starting="migration.isStartingMigration.value"
                  :error="svcError"
                  ready-title="Ready to migrate"
                  :ready-description="`Click &quot;Start Transfer&quot; to begin migrating your saved ${getServiceName(svcSource)} library (${serviceCollections.join(', ')}) to ${getServiceName(svcDestination)}.`"
                  :start-disabled-reason="svcStartDisabledReason"
                  :progress="realProgress"
                  :activity-log="activityLog"
                  start-label="Start Transfer"
                  @start="startServiceMigration"
                  @cancel="cancelServiceMigration"
                  :breakdown="transferBreakdown"
                  :breakdown-error="transferBreakdownError"
                  @retry-breakdown="retryLoadTransferBreakdown"
                  @view-details="openCurrentJobDetails"
                  @reset="resetServiceMode"
                />
              </div>

              <!-- STEP 1: Select Source Service -->
              <div v-else-if="currentStep === 0" key="step1" class="wizard-step">
                <h2 class="text-2xl font-bold text-ink mb-2">Select source service</h2>
                <p class="text-ink-2 mb-8">Choose where to transfer from</p>

                <div class="service-grid fluid-gap">
                  <button
                    v-for="service in sourceServices"
                    :key="service.id"
                    :data-service-id="service.id"
                    @click="selectTransferSource(service.id)"
                    :disabled="!isConnected(service.id)"
                    :class="[
                      'service-card relative fluid-panel-pad rounded-xl border-2 transition-all text-center',
                      !isConnected(service.id) ? 'disabled:opacity-50 cursor-not-allowed border-line-control bg-elevated' :
                      sourceService === service.id ? 'border-accent bg-accent-soft shadow-lg shadow-accent/10' :
                      'border-line-control hover:border-accent/50 hover:bg-elevated'
                    ]"
                  >
                    <div :class="['w-20 h-20 mx-auto rounded-2xl flex items-center justify-center mb-4 text-3xl', service.bgClass]">
                      <ServiceLogo :service="service.id" size="xl" :fallback-icon="service.icon" />
                    </div>
                    <h3 class="text-lg font-semibold text-ink mb-2">{{ service.name }}</h3>
                    <div class="flex items-center justify-center gap-2">
                      <span :class="['w-2 h-2 rounded-full', isConnected(service.id) ? 'bg-ok' : 'bg-ink-3']"></span>
                      <span :class="['text-xs font-medium', isConnected(service.id) ? 'text-ok' : 'text-ink-2']">
                        {{ isConnected(service.id) ? 'Connected' : 'Not Connected' }}
                      </span>
                    </div>
                    <!-- Selected Indicator -->
                    <div v-if="sourceService === service.id" class="absolute top-3 right-3 w-6 h-6 rounded-full bg-accent text-on-accent flex items-center justify-center">
                      <span class="material-symbols-outlined text-[16px]">check</span>
                    </div>
                  </button>
                </div>
                <label v-if="sourceService && accountsForService(sourceService).length > 1" class="block mt-4 text-sm">
                  Source account
                  <select v-model.number="sourceAccount" class="block w-full mt-1 rounded-lg border p-2 bg-surface" data-testid="transfer-source-account">
                    <option v-for="a in accountsForService(sourceService)" :key="a.id" :value="a.id">{{ formatAccountLabel(a) }} {{ a.is_active ? '(active)' : '' }}</option>
                  </select>
                </label>
              </div>

              <!-- STEP 2: Choose Content to Transfer -->
              <div v-else-if="currentStep === 1" key="step2" class="wizard-step">
                <h2 class="text-2xl font-bold text-ink mb-2">What do you want to transfer?</h2>
                <p class="text-ink-2 mb-8">Select the content types to transfer from your source library to the destination service</p>

                <div class="content-cards grid grid-cols-2 fluid-gap">
                  <button
                    v-for="content in contentTypes"
                    :key="content.id"
                    @click="toggleContentType(content.id)"
                    :disabled="content.disabled"
                    :aria-pressed="selectedContent.includes(content.id)"
                    :class="[
                      'content-card relative fluid-panel-pad rounded-xl border-2 transition-all text-left',
                      content.disabled ? 'disabled:opacity-50 cursor-not-allowed border-line-control' :
                      selectedContent.includes(content.id) ? 'border-accent bg-accent-soft' : 'border-line-control hover:border-accent/50'
                    ]"
                  >
                    <div class="flex items-start gap-4">
                      <div :class="['w-14 h-14 rounded-xl flex items-center justify-center', selectedContent.includes(content.id) ? 'bg-accent-soft text-accent' : 'bg-elevated text-ink-3']">
                        <span class="material-symbols-outlined text-[28px]">{{ content.icon }}</span>
                      </div>
                      <div class="flex-1">
                        <h3 class="text-lg font-semibold text-ink">{{ content.label }}</h3>
                        <p class="text-sm text-ink-2">{{ content.description }}</p>
                        <p v-if="content.disabled" class="mt-1 text-xs font-medium text-warn" data-testid="content-unavailable">Not available on any migration destination</p>
                      </div>
                    </div>
                    <!-- Checkbox -->
                    <div v-if="!content.disabled" :class="[
                      'absolute top-4 right-4 w-6 h-6 rounded-md border-2 flex items-center justify-center transition-all',
                      selectedContent.includes(content.id) ? 'bg-accent border-accent text-on-accent' : 'border-line-strong'
                    ]">
                      <span v-if="selectedContent.includes(content.id)" class="material-symbols-outlined text-[16px]">check</span>
                    </div>
                  </button>
                </div>
              </div>

              <!-- STEP 3: Select Destination Services -->
              <div v-else-if="currentStep === 2" key="step3" class="wizard-step">
                <h2 class="text-2xl font-bold text-ink mb-2">Transfer to...</h2>
                <p class="text-ink-2 mb-2">Select one or more destination services. Each destination needs its own preview and confirmation.</p>
                <!-- M-12: hoy solo arranca un destino por transferencia; se dice aquí y no en el último paso. -->
                <p class="text-sm text-warn mb-8" data-testid="one-destination-note">One transfer writes to one destination at a time: with several selected, preview each one and start them one by one.</p>

                <div class="service-grid fluid-gap">
                  <button
                    v-for="service in destinationChoices"
                    :key="service.id"
                    :data-service-id="service.id"
                    @click="toggleDestination(service.id)"
                    :disabled="!isConnected(service.id) || (service.id === sourceService && (!selectedAccountExists(service.id, sourceAccount) || accountsForService(service.id).length <= 1))"
                    :class="[
                      'service-card relative fluid-panel-pad rounded-xl border-2 transition-all text-center',
                      service.id === sourceService && (!selectedAccountExists(service.id, sourceAccount) || accountsForService(service.id).length <= 1) ? 'disabled:opacity-30 cursor-not-allowed border-line-control' :
                      !isConnected(service.id) ? 'disabled:opacity-50 cursor-not-allowed border-line-control bg-elevated' :
                      destinationServices.includes(service.id) ? 'border-accent bg-accent-soft shadow-lg shadow-accent/10' :
                      'border-line-control hover:border-accent/50 hover:bg-elevated'
                    ]"
                  >
                    <div :class="['w-20 h-20 mx-auto rounded-2xl flex items-center justify-center mb-4 text-3xl', service.bgClass]">
                      <ServiceLogo :service="service.id" size="xl" :fallback-icon="service.icon" />
                    </div>
                    <h3 class="text-lg font-semibold text-ink mb-2">{{ service.name }}</h3>
                    <!-- Real capability per destination (M00): declared collections, the rest shown as not available -->
                    <div class="flex flex-wrap items-center justify-center gap-1 mb-2" :data-testid="`capability-chips-${service.id}`">
                      <span
                        v-for="cell in capabilitiesFor(service.id)"
                        :key="cell.collection"
                        :class="[
                          'text-label-sm px-2 py-0.5 rounded-full border',
                          cell.supported ? 'text-accent-ink border-accent/30 bg-accent-soft font-medium' : 'text-ink-3 border-line line-through'
                        ]"
                      >
                        {{ CONTENT_LABELS[cell.collection] ?? cell.collection }}
                      </span>
                    </div>
                    <div class="flex items-center justify-center gap-2">
                      <span v-if="service.id === sourceService" class="text-xs text-warn font-medium">Source</span>
                      <template v-else>
                        <span :class="['w-2 h-2 rounded-full', isConnected(service.id) ? 'bg-ok' : 'bg-ink-3']"></span>
                        <span :class="['text-xs font-medium', isConnected(service.id) ? 'text-ok' : 'text-ink-2']">
                          {{ isConnected(service.id) ? 'Connected' : 'Not Connected' }}
                        </span>
                      </template>
                    </div>
                    <!-- Checkbox indicator -->
                    <div v-if="destinationServices.includes(service.id)" class="absolute top-3 right-3 w-6 h-6 rounded-full bg-accent text-on-accent flex items-center justify-center">
                      <span class="material-symbols-outlined text-[16px]">check</span>
                    </div>
                  </button>
                </div>

                <label v-for="dest in destinationServices.filter(id => accountsForService(id).length > 1)" :key="dest" class="block mt-4 text-sm">
                  Destination account ({{ dest }})
                  <select v-model.number="destinationAccounts[dest]" class="block w-full mt-1 rounded-lg border p-2 bg-surface" :data-testid="`transfer-destination-account-${dest}`">
                    <option v-for="a in accountsForService(dest)" :key="a.id" :value="a.id">{{ formatAccountLabel(a) }} {{ a.is_active ? '(active)' : '' }}</option>
                  </select>
                </label>
                <p v-if="capabilityConflicts.length > 0" class="mt-4 text-sm font-medium text-warn" data-testid="capability-conflict">
                  {{ capabilityConflictText() }} — deselect the content type or the destination; the engine only starts collections its capability matrix declares.
                </p>
                <div v-if="destinationChoices.length === 0" class="rounded-xl border border-line bg-elevated p-8 text-center">
                  <span class="material-symbols-outlined text-4xl text-ink-3 mb-2">cloud_off</span>
                  <p class="text-sm text-ink-2">The migration engine does not support any of your connected services as a destination yet.</p>
                </div>
              </div>

              <!-- STEP 4: Preview & Match Review -->
              <div v-else-if="currentStep === 3" key="step4" class="wizard-step">
                <h2 class="text-2xl font-bold text-ink mb-2">Review matches</h2>
                <p class="text-ink-2 mb-6" data-testid="preview-description">{{ previewDescription }}</p>

                <!-- Preview loading -->
                <MigrationPreviewIndicator v-if="migration.isPreviewing.value" :progress="migration.previewProgress.value" @cancel="migration.cancelPreview()" />

                <!-- Preview error -->
                <div v-else-if="previewError" data-testid="preview-error">
                  <ErrorMessage title="Could not build the migration preview" :message="previewError" retry-label="Retry" retry-testid="retry-preview" @retry="loadPreview" />
                </div>

                <template v-else>
                  <!-- Summary Cards (real preview numbers) -->
                  <div v-if="previewSummary.total !== null && previewSummary.total > 0" class="grid grid-cols-1 sm:grid-cols-3 fluid-gap mb-6">
                    <div class="fluid-card-pad rounded-xl bg-accent-soft border border-accent/20">
                      <div class="flex items-center gap-3">
                        <div class="w-10 h-10 rounded-lg bg-accent-soft flex items-center justify-center">
                          <span class="material-symbols-outlined text-accent">library_music</span>
                        </div>
                        <div>
                          <p class="text-xl font-bold text-ink" data-testid="preview-total">{{ previewSummary.total.toLocaleString() }}</p>
                          <p class="text-xs text-ink-2">Total Tracks</p>
                        </div>
                      </div>
                    </div>
                    <div class="fluid-card-pad rounded-xl bg-ok/5 border border-ok/20">
                      <div class="flex items-center gap-3">
                        <div class="w-10 h-10 rounded-lg bg-ok/10 flex items-center justify-center">
                          <span class="material-symbols-outlined text-ok">verified</span>
                        </div>
                        <div>
                          <p class="text-xl font-bold text-ok" data-testid="preview-matched">{{ previewSummary.matched.toLocaleString() }} <span class="text-xs font-normal">({{ matchedPercent }}%)</span></p>
                          <p class="text-xs text-ink-2">Matched</p>
                        </div>
                      </div>
                    </div>
                    <div class="fluid-card-pad rounded-xl bg-warn/5 border border-warn/20">
                      <div class="flex items-center gap-3">
                        <div class="w-10 h-10 rounded-lg bg-warn/10 flex items-center justify-center">
                          <span class="material-symbols-outlined text-warn">help</span>
                        </div>
                        <div>
                          <p class="text-xl font-bold text-warn" data-testid="preview-unmatched">{{ unmatchedCountDisplay.toLocaleString() }} <span class="text-xs font-normal">({{ unmatchedPercent }}%)</span></p>
                          <p class="text-xs text-ink-2">Without Match</p>
                        </div>
                      </div>
                    </div>
                  </div>

                  <!-- Honest empty source library -->
                  <div v-else-if="previewSummary.total !== null && previewSummary.total === 0 && !selectedCollections.includes('tracks')" class="rounded-xl border border-line bg-elevated p-6 text-center mb-6" data-testid="no-tracks-selected">
                    <p class="text-sm text-ink-2">This selection has no tracks to match. Albums and artists are counted below.</p>
                  </div>

                  <div v-else-if="previewSummary.total !== null && previewSummary.total === 0" data-testid="no-tracks-found" class="rounded-xl border border-line bg-elevated p-8 text-center mb-6">
                    <span class="material-symbols-outlined text-4xl text-ink-3 mb-2">library_music</span>
                    <p class="text-sm text-ink-2">No tracks found in your {{ getServiceName(sourceService) }} library. Go to Accounts to sync your {{ getServiceName(sourceService) }} account and import your tracks into Syncify before migrating.</p>
                  </div>

                  <!-- M04 (#169): dudosos y match manual antes de empezar -->
                  <MigrationReviewPanel
                    v-if="previewSummary.total !== null && previewSummary.total > 0"
                    :active="assistantMode !== 'service' && currentStep === 3"
                    :source-service="sourceService"
                    :source-account-id="sourceAccount"
                    :destination-service="destinationServices[0] || ''"
                    :destination-account-id="destinationAccounts[destinationServices[0]] ?? null"
                    :options="migration.defaultOptions"
                    @decided="applyReviewDecision"
                  />

                  <!-- Playlist previews (real, from the backend preview) -->
                  <div v-if="previewPlaylists.length > 0" class="border border-line rounded-xl overflow-hidden mb-6">
                    <div class="px-4 py-2.5 bg-elevated text-xs font-semibold text-ink-2 uppercase tracking-wide">Playlists</div>
                    <div v-for="playlist in previewPlaylists" :key="playlist.id" class="flex items-center justify-between px-4 py-3 border-b border-line last:border-0">
                      <span class="text-sm font-medium text-ink">{{ playlist.name }}</span>
                      <span class="text-xs text-ink-2">{{ playlist.matched_count }} / {{ playlist.track_count }} tracks matched</span>
                    </div>
                  </div>

                  <!-- Filter Pills and Match Review List (real items from the last migration on this route) -->
                  <div v-if="reviewItemsError" class="mb-6" data-testid="review-items-error">
                    <ErrorMessage
                      title="Could not load migration review items"
                      :message="reviewItemsError"
                      retry-label="Retry"
                      retry-testid="retry-review-items"
                      @retry="retryLoadReviewItems"
                    />
                  </div>
                  <template v-else-if="reviewJob">
                    <div class="flex items-center gap-2 mb-4">
                      <button
                        v-for="filter in matchFilterOptions"
                        :key="filter.id"
                        @click="selectReviewFilter(filter.id)"
                        :class="[
                          'px-4 py-2 rounded-full text-sm font-medium transition-all',
                          matchFilter === filter.id ? 'bg-accent text-on-accent' : 'bg-elevated text-ink-2 hover:bg-highest'
                        ]"
                      >
                        {{ filter.label }}
                        <span v-if="filter.count > 0" class="ml-2">({{ filter.count }})</span>
                      </button>
                    </div>

                    <div class="mb-2">
                    <p class="text-xs text-ink-2 mb-2">Unmatched and matched items from your last {{ reviewJob.source_service }} → {{ reviewJob.destination_service }} migration. You can attach a match manually — the next migration applies your manual matches instead of re-searching.</p>
                    <div class="match-preview border border-line rounded-xl overflow-hidden max-h-[300px] overflow-y-auto custom-scrollbar">
                      <div
                        v-for="item in visibleReviewItems"
                        :key="item.id"
                        data-testid="review-item-row"
                        class="match-row flex items-center gap-4 px-4 py-3 border-b border-line last:border-0 hover:bg-elevated"
                      >
                        <!-- Source Track -->
                        <div class="flex items-center gap-3 flex-1 min-w-0">
                          <div class="w-10 h-10 rounded-lg shrink-0 flex items-center justify-center bg-accent-soft text-accent-ink border border-accent/30">
                            <span class="material-symbols-outlined text-lg">music_note</span>
                          </div>
                          <div class="min-w-0">
                            <p class="text-sm font-medium text-ink truncate">
                              {{ item.source_track_title }}
                              <AppBadge v-if="item.kind === 'album' || item.kind === 'artist'" tone="accent" class="ml-1 align-middle">{{ item.kind }}</AppBadge>
                            </p>
                            <p v-if="item.kind !== 'artist'" class="text-xs text-ink-2 truncate">{{ item.source_track_artist }}</p>
                          </div>
                        </div>

                        <!-- Outcome -->
                        <div class="flex items-center gap-2 shrink-0">
                          <span v-if="item.status === 'matched' && item.match_method === 'manual'" class="match-confidence px-2 py-1 rounded-full text-xs font-bold bg-warn/10 text-warn">
                            Matched, not written yet
                          </span>
                          <span v-else-if="item.destination_track_id" class="match-confidence px-2 py-1 rounded-full text-xs font-bold bg-ok/10 text-ok">
                            Matched<template v-if="item.match_confidence !== null"> {{ Math.round(item.match_confidence * 100) }}%</template>
                          </span>
                          <span v-else-if="item.status === 'skipped'" class="match-confidence px-2 py-1 rounded-full text-xs font-bold bg-warn/10 text-warn">
                            No match found
                          </span>
                          <span v-else-if="item.status === 'failed'" class="match-confidence px-2 py-1 rounded-full text-xs font-bold bg-error/10 text-error">
                            Failed
                          </span>
                          <span v-else class="match-confidence px-2 py-1 rounded-full text-xs font-bold bg-elevated text-ink-2">
                            {{ item.status }}
                          </span>
                          <button
                            v-if="reviewJob.destination_account_id !== null && !item.destination_track_id && (item.status === 'skipped' || item.status === 'failed') && item.kind !== 'album' && item.kind !== 'artist'"
                            @click="openManualMatch(item, reviewJob.destination_service)"
                            class="btn btn--secondary btn--compact"
                          >
                            Search Manually
                          </button>
                        </div>
                      </div>
                    </div>
                    <button
                      v-if="reviewTotal > visibleReviewCount"
                      @click="showMoreReviewItems"
                      class="mt-2 text-sm text-accent hover:text-accent-hover font-medium"
                    >
                      Show more ({{ reviewTotal - visibleReviewCount }} remaining)
                    </button>
                    </div>
                  </template>

                  <!-- Honest note when there is no previous migration on this route -->
                  <div v-else class="rounded-xl border border-line bg-elevated p-6 mb-6">
                    <p class="text-sm text-ink-2">This will be the first migration from {{ getServiceName(sourceService) }} to {{ destinationNames }}. Track-level matches are computed and reviewed once the transfer starts.</p>
                  </div>
                </template>

                <!-- M03b (#424): paginated, cancellable preview + preflight gate -->
                <MigrationPreviewPanel
                  :source-service="sourceService"
                  :source-account-id="sourceAccount"
                  :destinations="transferPreviewDestinations"
                  :collections="selectedCollections"
                  :options="migration.defaultOptions"
                  @preflight="onTransferPreflight"
                />

                <!-- Skip Toggle -->
                <div class="flex items-center gap-3 mt-4 pt-4 border-t border-line">
                  <button
                    @click="skipNotFound = !skipNotFound"
                    data-testid="skip-not-found-toggle"
                    class="inline-flex min-h-8 min-w-8 items-center justify-center rounded transition-colors hover:bg-elevated"
                  >
                    <span :class="['w-5 h-5 rounded border-2 flex items-center justify-center transition-colors', skipNotFound ? 'bg-accent border-accent text-on-accent' : 'border-line-strong']">
                      <span v-if="skipNotFound" class="material-symbols-outlined text-[14px]">check</span>
                    </span>
                  </button>
                  <span class="text-sm text-ink-2">Skip all tracks with no match found<template v-if="unmatchedCountDisplay > 0"> ({{ unmatchedCountDisplay }} tracks)</template></span>
                </div>
              </div>

              <!-- STEP 5: Transfer in Progress (shared panel, real progress events) -->
              <div v-else-if="currentStep === 4" key="step5" class="wizard-step">
                <!-- M-05: «no changes made yet» solo antes de empezar a escribir. -->
                <div v-if="!transferStarted" class="mx-4 sm:mx-8 mt-5 rounded-xl border border-warn/40 bg-warn/5 p-4 text-sm text-ink" data-testid="transfer-safety-review">
                  <p class="font-semibold">Destination review · no changes made yet</p>
                  <p class="mt-2">Source: {{ getServiceName(sourceService) }} · {{ resolveMigrationAccountLabel(sourceAccount, 'service-wide', 'selected account') }}</p>
                  <p v-for="dest in destinationServices" :key="dest" class="mt-1">
                    Destination: {{ getServiceName(dest) }} · {{ resolveMigrationAccountLabel(destinationAccounts[dest], 'default account', 'selected account') }}
                    · {{ previewedPairMatches(dest) ? `${previewSummary.total ?? 0} items previewed` : 'not previewed' }}
                  </p>
                  <p class="mt-2" data-testid="transfer-safety-content-summary">{{ step5ContentSummary }}</p>
                  <p v-if="destinationServices.length !== 1" class="mt-2 font-medium text-warn" data-testid="batch-blocked">Batch writes are disabled: each destination account needs a verified preview and explicit confirmation.</p>
                  <label v-else class="mt-3 flex items-start gap-2 cursor-pointer">
                    <input v-model="transferConfirmed" type="checkbox" data-testid="confirm-transfer" class="mt-1" :disabled="!previewedPairMatches(destinationServices[0])">
                    <span>I confirm writing to this specific {{ getServiceName(destinationServices[0]) }} destination ({{ resolveMigrationAccountLabel(destinationAccounts[destinationServices[0]], 'default account', 'selected account') }}) after reviewing its preview.</span>
                  </label>
                </div>
                <MigrationTransferPanel
                  :started="transferStarted"
                  :complete="transferComplete"
                  :starting="migration.isStartingMigration.value"
                  :error="transferError"
                  :ready-description="`Click &quot;Start Transfer&quot; to begin migrating ${readyTrackCount} to ${destinationNames}.`"
                  :start-disabled-reason="startDisabledReason"
                  :ready-hint="destinationServices.length > 1 ? 'Multiple destinations are preview-only until each account has its own verified dry run; no remote write will start.' : 'This preview covers one destination only. Confirm the account and service before starting.'"
                  :progress="realProgress"
                  :activity-log="activityLog"
                  @start="startTransfer"
                  @cancel="cancelTransfer"
                  :breakdown="transferBreakdown"
                  :breakdown-error="transferBreakdownError"
                  @retry-breakdown="retryLoadTransferBreakdown"
                  @view-details="openCurrentJobDetails"
                  @reset="resetWizard"
                />
              </div>

            </Transition>
          </div>

          <!-- Wizard Footer / Navigation -->
          <div class="px-8 py-5 border-t border-line bg-lowest/60 flex items-center justify-between">
            <button
              v-if="activeStepIndex > 0"
              @click="prevStep"
              :disabled="transferRunning"
              data-testid="wizard-back"
              class="btn btn--ghost"
            >
              <span class="material-symbols-outlined">arrow_back</span>
              Back
            </button>
            <div v-else></div>

            <button
              v-if="activeStepIndex < activeSteps.length - 1"
              @click="nextStep"
              :disabled="!canProceed || transferRunning"
              class="btn btn--primary"
            >
              Next
              <span class="material-symbols-outlined">arrow_forward</span>
            </button>
          </div>
        </div>
      </div>

      <!-- Info Panel (Collapsible) -->
      <div class="w-full min-w-0 mt-8">
        <button @click="showInfoPanel = !showInfoPanel" class="w-full flex items-center justify-between px-6 py-4 bg-surface border border-line-control rounded-xl hover:bg-elevated transition-colors">
          <div class="flex items-center gap-3">
            <span class="material-symbols-outlined text-accent">help_outline</span>
            <span class="font-medium text-ink">How migration works</span>
          </div>
          <span :class="['material-symbols-outlined text-ink-3 transition-transform', showInfoPanel ? 'rotate-180' : '']">expand_more</span>
        </button>

        <Transition name="expand">
          <div v-if="showInfoPanel" class="mt-2 bg-surface border border-line rounded-xl overflow-hidden">
            <div v-for="(item, index) in infoItems" :key="item.title" :data-testid="`info-item-${item.id}`" class="border-b border-line last:border-0">
              <button
                @click="toggleInfoItem(index)"
                class="w-full flex items-center justify-between px-6 py-4 hover:bg-elevated transition-colors"
              >
                <span class="font-medium text-ink-2">{{ item.title }}</span>
                <span :class="['material-symbols-outlined text-ink-3 transition-transform', expandedInfo.includes(index) ? 'rotate-180' : '']">expand_more</span>
              </button>
              <div v-if="expandedInfo.includes(index)" class="px-6 pb-4 text-sm text-ink-2">
                {{ item.content }}
              </div>
            </div>
          </div>
        </Transition>
      </div>

      <!-- Migration History (M-07) -->
      <div class="migration-history w-full min-w-0 mt-8">
        <div class="flex items-center justify-between mb-4">
          <div>
            <h2 class="text-xl font-semibold text-ink">Migration History</h2>
            <p class="text-xs text-ink-2 mt-0.5">Audit log of previous service-to-service transfers (tracks matched, transferred, or failed). Records transfer operations, not listening history.</p>
          </div>
        </div>

        <div class="bg-surface border border-line rounded-xl overflow-hidden">
          <SkeletonRows v-if="combinedHistory.length === 0 && migration.isLoading.value" :count="4" label="Loading migration history…" />

          <!-- Empty State -->
          <div v-else-if="combinedHistory.length === 0" class="empty-state flex flex-col items-center justify-center p-12 text-center" data-testid="migration-history-empty">
            <span class="material-symbols-outlined text-5xl text-ink-3 mb-3">history</span>
            <h3 class="text-base font-medium text-ink-2 mb-1">No migration history</h3>
            <p class="text-sm text-ink-2 max-w-md">Completed and pending migrations will appear here. Detailed logs of matched, transferred, and skipped tracks will be recorded after running a transfer.</p>
          </div>

          <DataTable
            v-else
            class="history-table"
            caption="Migration history"
            :columns="historyColumns"
            :rows="visibleHistory"
            :row-key="(mig) => mig.id"
            header-row-class="border-b border-line bg-lowest/60"
            header-cell-class="px-4 py-3 text-label-sm font-semibold text-ink-2 uppercase tracking-wider"
            row-class="border-b border-line last:border-0 hover:bg-elevated transition-colors"
          >
            <template #cell-date="{ row: mig }">{{ mig.date }}</template>
            <template #cell-migration="{ row: mig }">
              <div class="flex items-center gap-2">
                <ServiceLogo :service="mig.source" size="md" :fallback-icon="getServiceMaterialIcon(mig.source, 'music_note')" />
                <span class="material-symbols-outlined text-ink-3 text-sm">arrow_forward</span>
                <ServiceLogo :service="mig.dest" size="md" :fallback-icon="getServiceMaterialIcon(mig.dest, 'music_note')" />
                <span class="text-sm text-ink-2">{{ mig.source }} → {{ mig.dest }}</span>
              </div>
            </template>
            <template #cell-content="{ row: mig }">{{ mig.totalCount }} tracks</template>
            <template #cell-status="{ row: mig }">
              <span :title="mig.errorMessage || undefined" data-testid="migration-status" :class="[
                'px-2 py-1 rounded-full text-xs font-medium', historyStatus(mig).tone
              ]">
                {{ historyStatus(mig).label }}
              </span>
            </template>
            <template #cell-successRate="{ row: mig }">
              <span :class="mig.successRate >= 95 ? 'text-ok' : mig.successRate >= 80 ? 'text-warn' : 'text-error'">{{ mig.successRate }}%</span>
              <span class="text-ink-2 ml-1">({{ mig.successCount }} / {{ mig.totalCount }})</span>
            </template>
            <template #cell-actions="{ row: mig }">
              <div class="flex items-center justify-end gap-1">
                <button @click="openMigrationDetails(mig)" class="btn btn--ghost btn--compact text-accent-ink">Details</button>
                <button
                  data-testid="migration-retry"
                  :disabled="!isTerminalMigration(mig.status) || retryingJobId !== null"
                  :title="isTerminalMigration(mig.status) ? 'Retry the items that failed, on the same destination account' : 'Available when the migration finishes'"
                  class="btn btn--ghost btn--compact"
                  @click="handleRetryMigration(mig)"
                >{{ retryingJobId === String(mig.id) ? 'Retrying…' : 'Retry failed' }}</button>
                <button
                  data-testid="migration-delete"
                  :disabled="!isTerminalMigration(mig.status)"
                  :title="isTerminalMigration(mig.status) ? 'Delete migration' : 'Cancel the migration before deleting it'"
                  class="btn btn--ghost btn--icon hover:text-error"
                  aria-label="Delete migration"
                  @click="handleDeleteMigration(String(mig.id))"
                >
                  <span class="material-symbols-outlined">delete</span>
                </button>
              </div>
            </template>
          </DataTable>

          <!-- Load More (paginates the real history client-side) -->
          <div v-if="combinedHistory.length > visibleHistoryCount" class="px-4 py-3 border-t border-line text-center">
            <button @click="visibleHistoryCount += historyPageSize" data-testid="history-load-more" class="text-sm text-accent hover:text-accent-hover font-medium">
              Load More ({{ combinedHistory.length - visibleHistoryCount }} remaining)
            </button>
          </div>
          <!-- M-28: older jobs stay reachable past the first backend page. -->
          <div v-else-if="migration.historyHasMore.value" class="px-4 py-3 border-t border-line text-center">
            <button @click="loadOlderMigrations" :disabled="migration.isLoading.value" data-testid="history-load-older" class="btn btn--ghost btn--compact">
              Load older migrations
            </button>
          </div>
        </div>
      </div>

      <!-- Saved Migration Presets Section (M-01) -->
      <div id="saved-templates" class="saved-templates w-full min-w-0 mt-8 mb-8">
        <div class="flex items-center justify-between mb-4">
          <div>
            <h2 class="text-xl font-semibold text-ink">Saved Migration Presets</h2>
            <p class="text-xs text-ink-2 mt-0.5">Save frequent transfer routes (source, destination, and options) as reusable presets to repeat transfers with one click.</p>
          </div>
          <button @click="openSaveTemplateModal" class="flex items-center gap-2 text-sm text-accent hover:text-accent-hover font-medium">
            <span class="material-symbols-outlined text-[16px]">add</span>
            Create Preset
          </button>
        </div>

        <!-- Empty State -->
        <SkeletonRows v-if="backendTemplates.length === 0 && migration.isLoadingTemplates.value" :count="2" label="Loading presets…" />
        <div v-else-if="backendTemplates.length === 0" class="bg-surface border border-line rounded-xl p-10 text-center">
          <span class="material-symbols-outlined text-4xl text-ink-3 mb-2">bookmark_border</span>
          <p class="text-sm text-ink-2">No presets yet. Set up a transfer in the wizard, then use Create Preset to keep it for one-click reuse.</p>
        </div>

        <div v-else class="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-3 fluid-gap">
          <div
            v-for="template in backendTemplates"
            :key="template.id"
            class="template-item bg-surface border border-line rounded-xl fluid-card-pad hover:border-accent/30 transition-colors"
          >
            <div class="flex items-start justify-between mb-3">
              <div>
                <div class="flex items-center gap-2 flex-wrap">
                  <h3 class="font-medium text-ink text-sm">{{ template.name }}</h3>
                  <AppBadge
                    v-if="template.schedule_enabled"
                    data-testid="template-schedule-badge"
                    variant="accent"
                  >
                    {{ formatTemplateScheduleLabel(template.schedule_interval_hours) }}
                  </AppBadge>
                </div>
                <p class="text-xs text-ink-2 mt-0.5">Updated: {{ parseSqliteUtc(template.updated_at)?.toLocaleDateString() ?? '—' }}</p>
              </div>
              <div class="flex gap-1">
                <button @click="editTemplate(template)" :disabled="transferRunning" class="p-1 text-ink-3 hover:text-ink transition-colors">
                  <span class="material-symbols-outlined text-[16px]">edit</span>
                </button>
                <button @click="handleDeleteTemplate(template.id)" class="p-1 text-ink-3 hover:text-error transition-colors">
                  <span class="material-symbols-outlined text-[16px]">delete</span>
                </button>
              </div>
            </div>

            <div class="flex items-center gap-2 mb-3 rounded-lg bg-lowest border border-line px-3 py-2">
              <ServiceLogo :service="template.source_service" size="md" :fallback-icon="getServiceMaterialIcon(template.source_service, 'music_note')" />
              <span class="material-symbols-outlined text-ink-3 text-sm">arrow_forward</span>
              <ServiceLogo :service="template.destination_service" size="md" :fallback-icon="getServiceMaterialIcon(template.destination_service, 'music_note')" />
              <span class="text-xs text-ink-2 ml-1 truncate">{{ template.description || 'Migration preset' }}</span>
            </div>

            <button data-testid="template-apply" :disabled="transferRunning" @click="useTemplate(template)" class="btn btn--secondary btn--compact w-full justify-center">
              Apply Preset
            </button>
          </div>
        </div>
      </div>

    </div>

    <!-- Migration Details Modal -->
    <BaseModal
      :open="showDetailsModal"
      :title="`${selectedMigration?.source ?? ''} → ${selectedMigration?.dest ?? ''}`"
      :subtitle="selectedMigration?.date"
      size="lg"
      @close="showDetailsModal = false"
    >
      <template #icon>
        <span class="flex shrink-0 items-center gap-1 text-accent" aria-hidden="true">
          <ServiceLogo v-if="selectedMigration" :service="selectedMigration.source" size="lg" :fallback-icon="getServiceMaterialIcon(selectedMigration.source, 'music_note')" />
          <AppIcon :name="ICONS.nav.next" size="sm" class="text-ink-3" />
          <ServiceLogo v-if="selectedMigration" :service="selectedMigration.dest" size="lg" :fallback-icon="getServiceMaterialIcon(selectedMigration.dest, 'music_note')" />
        </span>
      </template>
      <div>
        <!-- M-07: motivo del fallo del trabajo, seleccionable y con Copy. -->
        <ErrorMessage
          v-if="selectedMigration?.errorMessage"
          class="mb-4"
          title="This migration stopped with an error"
          :message="selectedMigration.errorMessage"
          data-testid="migration-job-error"
        />
        <!-- Summary Stats -->
        <div class="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-4 fluid-gap mb-6">
          <div class="rounded-xl bg-elevated fluid-card-pad text-center">
            <p class="text-2xl font-bold text-ink">{{ selectedMigration?.totalCount }}</p>
            <p class="form-hint">Total Items</p>
          </div>
          <div class="text-center fluid-card-pad bg-ok/5 rounded-xl">
            <p class="text-2xl font-bold text-ok">{{ selectedMigration?.successCount }}</p>
            <p class="form-hint">Successful</p>
          </div>
          <div class="text-center fluid-card-pad bg-error/5 rounded-xl">
            <p class="text-2xl font-bold text-error">{{ selectedMigration?.failedCount }}</p>
            <p class="form-hint">Failed</p>
          </div>
          <div class="rounded-xl bg-elevated fluid-card-pad text-center">
            <p class="text-2xl font-bold text-ink-2">{{ selectedMigration?.skippedCount }}</p>
            <p class="form-hint">Skipped</p>
          </div>
        </div>

        <!-- Failed Tracks (real items of the job) -->
        <div v-if="(selectedMigration?.failedCount ?? 0) > 0 || failedTracksCount > 0" class="mb-4">
          <button @click="toggleFailedTracks" class="flex w-full items-center justify-between rounded-lg border border-error/20 bg-error/5 px-4 py-3 transition-colors hover:bg-error/10">
            <span class="font-medium text-error">Failed Tracks ({{ failedTracksCount }})</span>
            <span :class="['material-symbols-outlined text-error transition-transform', showFailedTracks ? 'rotate-180' : '']">expand_more</span>
          </button>
          <div v-if="showFailedTracks" class="mt-2 border border-line rounded-lg overflow-hidden">
            <div v-for="track in failedTracks.slice(0, detailsLimit)" :key="track.id" class="px-4 py-3 border-b border-line last:border-0 flex items-center justify-between">
              <div class="min-w-0">
                <p class="text-sm font-medium text-ink">
                  {{ track.source_track_title }}
                  <AppBadge v-if="track.kind === 'album' || track.kind === 'artist'" tone="accent" class="ml-1 align-middle" data-testid="item-kind-badge">{{ track.kind }}</AppBadge>
                </p>
                <p v-if="track.kind !== 'artist'" class="form-hint">{{ track.source_track_artist }}</p>
                <p class="text-xs text-error mt-1">{{ formatMigrationErrorMessage(track.error_message, 'Transfer failed') }}</p>
              </div>
              <button v-if="track.kind !== 'album' && track.kind !== 'artist'" @click="openManualMatch(track, selectedMigration?.dest || destinationServices[0])" :disabled="!selectedMigration?.destination_account_id" class="btn btn--secondary btn--compact ml-3 shrink-0">
                Search Manually
              </button>
            </div>
          </div>
        </div>

        <!-- Skipped Tracks (real items of the job) -->
        <div v-if="(selectedMigration?.skippedCount ?? 0) > 0 || skippedTracksCount > 0">
          <button @click="toggleSkippedTracks" class="flex w-full items-center justify-between rounded-lg border border-line-control bg-elevated px-4 py-3 transition-colors hover:bg-accent-tint">
            <span class="font-medium text-ink">Skipped Tracks ({{ skippedTracksCount }})</span>
            <span :class="['material-symbols-outlined text-ink-3 transition-transform', showSkippedTracks ? 'rotate-180' : '']">expand_more</span>
          </button>
          <div v-if="showSkippedTracks" class="mt-2 border border-line rounded-lg overflow-hidden">
            <div v-for="track in skippedTracks.slice(0, detailsLimit)" :key="track.id" class="px-4 py-3 border-b border-line last:border-0 flex items-center justify-between">
              <div class="min-w-0">
                <p class="text-sm font-medium text-ink">
                  {{ track.source_track_title }}
                  <AppBadge v-if="track.kind === 'album' || track.kind === 'artist'" tone="accent" class="ml-1 align-middle" data-testid="item-kind-badge">{{ track.kind }}</AppBadge>
                </p>
                <p v-if="track.kind !== 'artist'" class="form-hint">{{ track.source_track_artist }}</p>
                <p class="text-xs text-warn mt-1">{{ formatMigrationErrorMessage(track.error_message, 'No match found on the destination service') }}</p>
              </div>
              <button v-if="track.kind !== 'album' && track.kind !== 'artist'" @click="openManualMatch(track, selectedMigration?.dest || destinationServices[0])" :disabled="!selectedMigration?.destination_account_id" class="btn btn--secondary btn--compact ml-3 shrink-0">
                Search Manually
              </button>
            </div>
          </div>
        </div>

        <!-- M-21: manual matches are saved, not written; list them so the
             counts and the lists agree. -->
        <div v-if="pendingMatchesCount > 0" class="mt-4 rounded-lg border border-warn/40 bg-warn/5 px-4 py-3" data-testid="pending-manual-matches">
          <div class="flex items-start justify-between gap-3">
            <div>
              <p class="font-medium text-ink">Matched, not written yet ({{ pendingMatchesCount }})</p>
              <p class="text-xs text-ink-2 mt-1">The next migration on this route writes them.</p>
            </div>
            <button
              v-if="detailsRetryCard"
              type="button"
              data-testid="pending-retry-now"
              class="btn btn--secondary btn--compact shrink-0"
              :disabled="retryingJobId !== null"
              @click="handleRetryMigration(detailsRetryCard)"
            >Retry now</button>
          </div>
          <ul class="mt-2 text-xs text-ink-2">
            <li v-for="track in pendingMatches.slice(0, detailsLimit)" :key="track.id" class="truncate">{{ track.source_track_title }} · {{ track.source_track_artist }}</li>
          </ul>
        </div>

        <button
          v-if="detailsHidden > 0"
          type="button"
          data-testid="details-show-more"
          class="mt-3 btn btn--ghost btn--compact"
          @click="showMoreDetails"
        >Show more ({{ detailsHidden }} remaining)</button>

        <!-- Journal and best-effort undo (M07b #426) -->
        <div v-if="migrationJournal.length > 0" class="mt-4" data-testid="migration-journal">
          <div class="flex items-start justify-between gap-3 mb-2">
            <div>
              <SectionHeading class="font-medium text-ink">Created on the destination</SectionHeading>
              <p class="text-xs text-ink-2 mt-1">What this job wrote, with its destination account. Undo only removes objects this job created; anything that already existed stays.</p>
              <p v-if="journalLoading" class="text-xs text-ink-2 mt-1">Loading journal…</p>
            </div>
            <button
              data-testid="undo-migration-btn"
              :disabled="undoBusy || undoableJournal.length === 0 || !isTerminalMigration(selectedMigration?.status)"
              :title="isTerminalMigration(selectedMigration?.status) ? undefined : 'Available when the migration finishes'"
              @click="handleUndoMigration"
              class="btn btn--danger btn--compact shrink-0"
            >
              {{ undoBusy ? 'Undoing…' : `Undo created (${undoableJournal.length})` }}
            </button>
          </div>
          <div v-if="undoReport" class="mb-2 px-4 py-3 rounded-lg text-xs" :class="undoReport.failed + undoReport.unsupported > 0 ? 'bg-warn/10 text-warn' : 'bg-ok/10 text-ok'" data-testid="undo-report">
            <p class="font-medium">Undo result: {{ undoReport.undone }} removed · {{ undoReport.failed }} not removed · {{ undoReport.unsupported }} not supported by the provider · {{ undoReport.skipped_preexisting + undoReport.skipped_unknown }} kept because they already existed.</p>
          </div>
          <div class="border border-line rounded-lg overflow-hidden">
            <div v-for="entry in migrationJournal.slice(0, detailsLimit)" :key="entry.id" class="px-4 py-3 border-b border-line last:border-0 flex items-center justify-between" :data-testid="`journal-entry-${entry.id}`">
              <div class="min-w-0">
                <p class="text-sm font-medium text-ink">
                  {{ journalCollectionLabel(entry.collection) }}
                  <span class="font-mono text-xs text-ink-2 ml-1">{{ entry.destination_id }}</span>
                  <span v-if="entry.container_id" class="text-xs text-ink-2 ml-1">· playlist {{ entry.container_id }}</span>
                </p>
                <p class="text-xs text-ink-2 mt-1">{{ getServiceName(entry.destination_service) }} · {{ journalAccountLabel(entry) }}</p>
                <p v-if="entry.undo_error" class="text-xs text-error mt-1">{{ entry.undo_error }}</p>
              </div>
              <span :class="['shrink-0 ml-3 px-2 py-1 rounded-full text-label-sm font-bold', journalStateClass(entry)]" data-testid="journal-state">
                {{ journalStateLabel(entry) }}
              </span>
            </div>
          </div>
        </div>
      </div>
      <template #footer>
        <button
          v-if="failedTracksCount + skippedTracksCount > 0"
          type="button"
          data-testid="export-unmatched-csv-btn"
          :disabled="isExportingUnmatched"
          class="btn btn--secondary"
          @click="exportUnmatchedCsv"
        >
          {{ isExportingUnmatched ? 'Exporting…' : 'Export unmatched CSV' }}
        </button>
        <button @click="showDetailsModal = false" class="btn btn--primary">
          Close
        </button>
      </template>
    </BaseModal>

    <!-- Manual Match Modal (real search + match against the destination service) -->
    <BaseModal
      :open="showManualMatchModal && !!manualMatchTarget"
      :title="`Find a match for &quot;${manualMatchTarget?.source_track_title ?? ''}&quot;`"
      :subtitle="`${manualMatchTarget?.source_track_artist ?? ''} · searching ${manualMatchService}`"
      :icon="ICONS.library.findMatch"
      data-testid="manual-match-modal"
      @close="closeManualMatch"
    >
      <div>
        <div class="mb-4 flex items-center gap-2">
          <input
            v-model="manualSearchQuery"
            type="text"
            :aria-label="`Search ${manualMatchService} for this track`"
            data-testid="manual-match-search-input"
            :placeholder="`Search ${manualMatchService} for this track...`"
            class="form-field"
            @keyup.enter="runManualSearch"
          >
          <button
            @click="runManualSearch"
            :disabled="!manualSearchQuery.trim() || migration.isSearching.value"
            data-testid="manual-match-search-btn"
            class="btn btn--primary"
          >
            {{ migration.isSearching.value ? 'Searching...' : 'Search' }}
          </button>
        </div>

        <!-- Manual match feedback -->
        <p v-if="manualMatchMessage" class="mb-3 text-sm text-error">{{ manualMatchMessage }}</p>

        <!-- Loading -->
        <div v-if="migration.isSearching.value" class="flex items-center justify-center gap-2 py-8 text-ink-2">
          <AppIcon :name="ICONS.sync.sync" size="sm" class="animate-spin text-accent" />
          Searching {{ manualMatchService }}...
        </div>

        <ErrorMessage
          v-else-if="migration.searchError.value"
          title="The search failed"
          :message="migration.searchError.value"
          retry-label="Retry"
          retry-testid="manual-match-search-retry"
          data-testid="manual-match-search-error"
          @retry="runManualSearch"
        />

        <!-- Results -->
        <div v-else-if="migration.searchResults.value.length > 0" class="max-h-[320px] overflow-y-auto rounded-xl border border-line">
          <div
            v-for="result in migration.searchResults.value"
            :key="result.track_id"
            data-testid="manual-match-result"
            class="flex items-center gap-3 border-b border-line px-4 py-3 last:border-0 hover:bg-elevated"
          >
            <div class="min-w-0 flex-1">
              <p class="text-sm font-medium text-ink truncate">{{ result.title }}</p>
              <p class="truncate text-xs text-ink-2">{{ result.artist }}<template v-if="result.album"> · {{ result.album }}</template></p>
            </div>
            <AppBadge v-if="result.quality" tone="warn" class="shrink-0">{{ result.quality }}</AppBadge>
            <span class="shrink-0 text-xs text-ink-2">{{ Math.round(result.confidence * 100) }}%</span>
            <button
              @click="applyManualMatch(result)"
              :disabled="manualMatchBusy"
              data-testid="manual-match-apply"
              class="btn btn--secondary btn--compact shrink-0"
            >
              Use this match
            </button>
          </div>
        </div>

        <!-- Honest empty state -->
        <EmptyState
          v-else-if="manualSearchPerformed"
          data-testid="manual-match-no-results"
          kind="filtered"
          compact
          :icon="ICONS.library.noResults"
          :title="`No results for &quot;${lastManualQuery}&quot; on ${manualMatchService}.`"
          hint="Try a different query."
        />

        <!-- Initial hint -->
        <EmptyState
          v-else
          compact
          :icon="ICONS.library.findMatch"
          title="Search the destination service"
          hint="Search the destination service and pick the right track to attach to this item."
        />
      </div>
      <template #footer>
        <button @click="closeManualMatch" class="btn btn--secondary">
          Close
        </button>
      </template>
    </BaseModal>

    <!-- Save Template Modal -->
    <BaseModal
      :open="showSaveTemplateModal"
      title="Save as Preset"
      :icon="ICONS.action.save"
      size="md"
      @close="showSaveTemplateModal = false"
    >
      <div class="space-y-4">
        <div v-if="!sourceService || destinationServices.length === 0" class="notice-banner is-warn">
          <AppIcon :name="ICONS.status.warning" size="sm" />
          <p>Select a source and at least one destination service in the wizard first — the preset stores the current selection.</p>
        </div>
        <div>
          <label class="form-label" for="migration-preset-name">Preset Name</label>
          <input id="migration-preset-name" v-model="newTemplateName" type="text" placeholder="My Migration Preset" class="form-field">
        </div>
        <div class="rounded-lg border border-line bg-lowest p-3 space-y-3">
          <label class="flex items-center justify-between gap-3 cursor-pointer">
            <div>
              <p class="text-sm font-medium text-ink">Recurring add-only playlist sync</p>
              <p class="text-xs text-ink-2">Automatically append newly added source tracks to destination playlists without deleting existing tracks.</p>
            </div>
            <input
              v-model="templateScheduleEnabled"
              data-testid="template-schedule-enabled"
              type="checkbox"
              class="rounded text-accent accent-accent focus:ring-accent bg-elevated border-transparent"
            >
          </label>
          <div v-if="templateScheduleEnabled" class="space-y-3 pt-1">
            <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
              <div>
                <label class="form-label" for="migration-preset-cadence">Cadence</label>
                <select
                  id="migration-preset-cadence"
                  v-model="templateScheduleCadence"
                  data-testid="template-schedule-cadence"
                  class="form-field"
                >
                  <option value="daily">Daily (every 24h)</option>
                  <option value="weekly">Weekly (every 7 days)</option>
                  <option value="custom">Custom hours</option>
                </select>
              </div>
              <div v-if="templateScheduleCadence === 'custom'">
                <label class="form-label" for="migration-preset-custom-hours">Interval (hours)</label>
                <input
                  id="migration-preset-custom-hours"
                  v-model.number="templateScheduleCustomHours"
                  data-testid="template-schedule-custom-hours"
                  type="number"
                  min="1"
                  max="720"
                  step="1"
                  class="form-field"
                >
              </div>
            </div>

            <div class="space-y-2 pt-2 border-t border-line/60" data-testid="template-playlist-scope">
              <p class="form-label mb-1">Playlist scope</p>
              <div class="flex flex-wrap gap-3">
                <label class="inline-flex items-center gap-2 text-xs text-ink cursor-pointer">
                  <input
                    v-model="templatePlaylistScopeMode"
                    type="radio"
                    value="all"
                    data-testid="template-playlist-scope-all"
                    class="text-accent accent-accent focus:ring-accent"
                  >
                  <span>All source playlists</span>
                </label>
                <label class="inline-flex items-center gap-2 text-xs text-ink cursor-pointer">
                  <input
                    v-model="templatePlaylistScopeMode"
                    type="radio"
                    value="selected"
                    data-testid="template-playlist-scope-selected"
                    class="text-accent accent-accent focus:ring-accent"
                  >
                  <span>Selected playlists</span>
                </label>
              </div>

              <div v-if="templatePlaylistScopeMode === 'selected'" class="space-y-2 pt-1">
                <div class="flex items-center gap-2">
                  <input
                    v-model="templatePlaylistSearch"
                    type="search"
                    data-testid="template-playlist-search"
                    placeholder="Filter source playlists..."
                    class="form-field text-xs py-1"
                  >
                  <button
                    v-if="filteredSourcePlaylists.length > 0"
                    type="button"
                    data-testid="template-playlist-select-all"
                    class="shrink-0 px-2 py-1 text-xs rounded border border-line-control bg-surface text-ink hover:bg-elevated"
                    @click="selectAllFilteredTemplatePlaylists"
                  >
                    Select all
                  </button>
                  <button
                    v-if="selectedTemplatePlaylistCount > 0"
                    type="button"
                    data-testid="template-playlist-clear"
                    class="shrink-0 px-2 py-1 text-xs rounded border border-line-control bg-surface text-ink-2 hover:bg-elevated"
                    @click="clearSelectedTemplatePlaylists"
                  >
                    Clear
                  </button>
                </div>

                <p v-if="sourcePlaylistsLoading" class="text-xs text-ink-2 py-1">
                  Loading source playlists…
                </p>
                <p v-else-if="sourcePlaylistsError" role="alert" class="text-xs text-error py-1">
                  {{ sourcePlaylistsError }}
                </p>
                <div
                  v-else-if="filteredSourcePlaylists.length > 0"
                  class="max-h-44 overflow-y-auto custom-scrollbar rounded-lg border border-line bg-surface divide-y divide-line/60"
                  data-testid="template-playlist-list"
                >
                  <label
                    v-for="playlist in filteredSourcePlaylists"
                    :key="playlistServiceId(playlist)"
                    data-testid="template-playlist-option"
                    class="flex items-center justify-between gap-2 px-3 py-2 text-xs text-ink hover:bg-elevated cursor-pointer"
                  >
                    <span class="flex items-center gap-2 min-w-0">
                      <input
                        type="checkbox"
                        :checked="isTemplatePlaylistSelected(playlistServiceId(playlist))"
                        :value="playlistServiceId(playlist)"
                        data-testid="template-playlist-checkbox"
                        class="rounded text-accent accent-accent focus:ring-accent bg-elevated border-transparent"
                        @change="toggleTemplatePlaylist(playlistServiceId(playlist))"
                      >
                      <span class="truncate font-medium">{{ playlist.name }}</span>
                    </span>
                    <span class="shrink-0 text-ink-2">{{ playlist.track_count }} tracks</span>
                  </label>
                </div>
                <p v-else class="text-xs text-ink-2 py-1" data-testid="template-playlist-empty">
                  {{ templatePlaylistSearch.trim() ? 'No playlists match your filter.' : 'No synced playlists found for the selected source account.' }}
                </p>
                <p class="text-xs text-ink-2" data-testid="template-playlist-selected-count">
                  {{ selectedTemplatePlaylistCount > 0 ? `${selectedTemplatePlaylistCount} playlist${selectedTemplatePlaylistCount === 1 ? '' : 's'} selected` : 'No specific playlists selected (all source playlists will sync).' }}
                </p>
              </div>
            </div>
          </div>
        </div>
        <p class="form-hint">Saves the current wizard selection: source {{ sourceService || 'not selected' }}, destination {{ destinationServices[0] || 'not selected' }}, content {{ selectedContent.join(', ') || 'none' }}. Saving with an existing name updates that preset.</p>
      </div>
      <template #footer>
        <button @click="showSaveTemplateModal = false" class="btn btn--secondary">
          Cancel
        </button>
        <button @click="saveTemplate" :disabled="!sourceService || destinationServices.length === 0 || !newTemplateName.trim() || isSavingTemplate" class="btn btn--primary">
          {{ isSavingTemplate ? 'Saving...' : 'Save Preset' }}
        </button>
      </template>
    </BaseModal>
  </div>
</template>

<script setup lang="ts">
import { parseSqliteUtc } from '@/utils/statusTelemetry'
import {
  getServiceBgClass,
  getServiceMaterialIcon,
  getServiceMetadata,
} from '@/utils/serviceMetadata'
import PageHeader from '@/components/ui/PageHeader.vue'
import SectionHeading from '@/components/ui/SectionHeading.vue'
import AppBadge from '@/components/ui/AppBadge.vue'
import BaseModal from '@/components/ui/BaseModal.vue'
import DataTable, { type DataTableColumn } from '@/components/ui/DataTable.vue'
import ServiceLogo from '@/components/ui/ServiceLogo.vue'
import AppIcon from '@/components/ui/AppIcon.vue'
import EmptyState from '@/components/ui/EmptyState.vue'
import { ICONS } from '@/design/icons'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import ProgressBar from '@/components/ui/ProgressBar.vue'
import SkeletonRows from '@/components/ui/SkeletonRows.vue'
import { ref, computed, onMounted, onUnmounted, watch } from 'vue'
import { useTablist } from '@/composables/useTablist'
import { useRouteQuery } from '@/composables/useRouteQuery'
import { useMigration } from '../composables/useMigration'
// R13: unified confirm; previously relied on the native global window.confirm.
import { useToast, confirm } from '../composables/useToast'
import { formatActionError, reportActionError } from '../composables/useActionError'
import { accountsApi } from '../api/accounts'
import { toolsApi } from '../api/tools'
import { getPlaylists } from '../api/playlists'
import { exportMigrationUnmatchedCsv, getMigrationItemsPage, getMigrationItemSummary, getMigrationJournal, migrationPreflightReason, undoMigration } from '../api/migration'
import MigrationPreviewIndicator from '../components/MigrationPreviewIndicator.vue'
import MigrationTransferPanel, { type MigrationActivityEntry } from '../components/MigrationTransferPanel.vue'
import MigrationPreviewPanel from '../components/MigrationPreviewPanel.vue'
import MigrationReviewPanel from '../components/MigrationReviewPanel.vue'
import MigrationMultiSourcePanel, { type MultiSourceDetailsPayload } from '../components/MigrationMultiSourcePanel.vue'
import type { MigrationItem, MigrationItemFilter, MigrationItemSummary, MigrationOptions, MigrationTemplate, Playlist, ServiceStatus, Account, DestinationTrackMatch, MigrationJournalEntry, MigrationJournalCollection, MigrationUndoReport, MigrationPreflightReport, MigrationPreviewDestination } from '../api/types'
// The account label in a migration dropdown must be the SAME identity the
// Accounts and Settings screens show, never the raw backend string (which can be
// an opaque provider id or a session placeholder).
import { formatAccountLabel } from '../composables/useAccountsStatus'

// Initialize migration composable for backend integration
const migration = useMigration()
const toast = useToast()

// Load history, templates, service auth statuses, the engine's supported
// destinations and its capability matrix on mount; setup event listener
onMounted(async () => {
  await Promise.all([
    migration.loadHistory(),
    migration.loadTemplates(),
    migration.loadSupportedDestinations(),
    migration.loadCapabilities(),
    loadServiceStatuses(),
    loadAccounts(),
  ])
  initialDataLoaded.value = true
  await migration.setupProgressListener()

  // M-04: Re-engage in-flight migration job on mount
  const running = migration.getActiveRunningJob()
  if (running) {
    sourceService.value = running.source_service
    sourceAccount.value = running.source_account_id ?? null
    destinationServices.value = [running.destination_service]
    if (running.destination_account_id) {
      destinationAccounts.value[running.destination_service] = running.destination_account_id
    }
    svcSource.value = running.source_service
    svcSourceAccount.value = running.source_account_id ?? null
    svcDestination.value = running.destination_service
    svcDestinationAccount.value = running.destination_account_id ?? null

    transferStarted.value = true
    transferComplete.value = false
    svcStarted.value = true
    svcComplete.value = false
    currentStep.value = 4
  }
  // After the running job is restored: editing a preset rewrites the selection.
  tryOpenPendingEditTemplate()
})

// Cleanup event listener on unmount
onUnmounted(() => {
  void migration.cancelPreview()
  migration.cleanup()
})

/** Real auth status of every service, from the backend accounts DB. */
const serviceStatuses = ref<ServiceStatus[]>([])
const migrationAccounts = ref<Account[]>([])
async function loadAccounts(): Promise<void> {
  try { migrationAccounts.value = await accountsApi.getAccounts() }
  catch (e) { console.error('Failed to load accounts for migration:', e) }
}

function accountsForService(service: string): Account[] {
  return migrationAccounts.value.filter(a => a.service_name?.toLowerCase() === service.toLowerCase())
}
function defaultAccount(service: string): number | null {
  const matches = accountsForService(service)
  return (matches.find(a => a.is_active && !a.credentials_invalid)
    ?? matches.find(a => !a.credentials_invalid))?.id ?? null
}
function selectedAccountExists(service: string, id: number | null): boolean {
  return typeof id === 'number' && accountsForService(service).some(account => account.id === id)
}
function accountSelectionValid(service: string, id: number | null): boolean {
  const accounts = accountsForService(service)
  return accounts.length === 0 || accounts.some(account => account.id === id && !account.credentials_invalid)
}
function unsafeSameServicePair(destination: string, source: string, sourceId: number | null, destinationId: number | null): boolean {
  // A null source reads the whole service mirror, including playlists. Never
  // treat it as the active account for a same-service transfer or preview.
  return destination === source && (!selectedAccountExists(source, sourceId) || !selectedAccountExists(destination, destinationId) || sourceId === destinationId)
}


async function loadServiceStatuses(): Promise<void> {
  try {
    serviceStatuses.value = await accountsApi.getServiceStatuses()
  } catch (e) {
    console.error('Failed to load service statuses:', e)
  }
}

/** Legacy service-level status fallback when the account list has no rows. */
const connectedServiceIds = computed(() => {
  return new Set(
    serviceStatuses.value
      .filter(s => s.connected && !s.credentials_invalid)
      .map(s => s.name.toLowerCase())
  )
})

function isConnected(serviceId: string): boolean {
  const accounts = accountsForService(serviceId)
  // When accounts exist, the selected row (not the service-wide active status)
  // determines whether this service can be used in the wizard.
  if (accounts.length > 0) return accounts.some(a => !a.credentials_invalid)
  return connectedServiceIds.value.has(serviceId)
}

// Migration schema/state audit (IN-5)
async function runSchemaAudit() {
  try {
    await migration.runAudit()
  } catch (err) {
    reportActionError({
      title: 'Could not check migration database',
      error: err,
      context: 'Migration audit failed:',
      retry: () => runSchemaAudit(),
    })
  }
}

// Cancel must work while the job runs: progress events carry the real job_id.
watch(() => migration.progress.status, (newStatus) => {
  if (newStatus === 'cancelled') {
    transferStarted.value = false
    svcStarted.value = false
  } else if (newStatus === 'completed' || newStatus === 'failed') {
    transferComplete.value = true
    svcComplete.value = true
  }
})

// M-18: a job started here (wizard, multi-source, retry) is not in the loaded
// history yet; read it so the banner shows the job's own route.
watch(() => migration.progress.job_id, (jobId) => {
  if (!jobId || migration.progress.status !== 'running') return
  if (migration.history.value.some(j => j.id === jobId && j.status === 'running')) return
  void migration.loadHistory()
})

// Active in-flight job for the persistent top banner (M-03 / M-04)
const activeInFlightJob = computed(() => {
  const job = migration.history.value.find(j => j.id === migration.progress.job_id && j.status === 'running')
    ?? migration.getActiveRunningJob()
  if (job) return job
  if (migration.progress.status === 'running' && migration.progress.job_id) {
    return {
      id: migration.progress.job_id,
      source_service: sourceService.value || svcSource.value || 'Source',
      destination_service: destinationServices.value[0] || svcDestination.value || 'Destination'
    } as any
  }
  return null
})

function goToRunningTransfer(): void {
  if (assistantMode.value === 'service') {
    svcStarted.value = true
    svcStep.value = 3
  } else {
    currentStep.value = 4
    transferStarted.value = true
  }
}

// Real progress from the backend (migration-progress events via useMigration)
const realProgress = computed(() => {
  const p = migration.progress
  const percent = p.total_items > 0 ? Math.round((p.current_item / p.total_items) * 100) : 0
  return {
    current: p.current_item,
    total: p.total_items,
    percent,
    // M-16: «completed» del backend junta lo escrito y lo que ya estaba.
    transferred: p.completed_count - (p.preexisting_count ?? 0),
    preexisting: p.preexisting_count ?? 0,
    failed: p.failed_count,
    skipped: p.skipped_count,
    currentAction: p.current_action || p.current_track || 'Processing...',
    currentKind: p.current_kind || '',
    status: p.status,
    eta: p.eta || 'calculating...',
    speed: p.speed > 0 ? p.speed.toFixed(1) : '—'
  }
})

// M-19: what the finished job added, per collection.
const transferBreakdown = ref<Record<string, number>>({})
const transferBreakdownError = ref<string | null>(null)
const transferBreakdownJobId = ref<string | null>(null)
let transferBreakdownLoadSeq = 0

// Activity log built from real migration-progress events.
const activityLog = ref<MigrationActivityEntry[]>([])
const lastProgressCounts = { failed: 0, skipped: 0, completed: 0 }

watch(() => migration.progress.current_item, () => {
  const p = migration.progress
  if (!p.job_id || p.status === 'idle') return

  let status: MigrationActivityEntry['status'] = 'ok'
  let message = p.current_action || p.current_track
  if (p.failed_count > lastProgressCounts.failed) {
    status = 'failed'
    message = p.current_track ? `Failed: ${p.current_track}` : (message || 'Item failed')
  } else if (p.skipped_count > lastProgressCounts.skipped) {
    status = 'skipped'
    message = p.current_track ? `Skipped: ${p.current_track}` : (message || 'Item skipped')
  } else if (!message) {
    message = `Processing item ${p.current_item}`
  }

  lastProgressCounts.failed = p.failed_count
  lastProgressCounts.skipped = p.skipped_count
  lastProgressCounts.completed = p.completed_count

  activityLog.value.unshift({ id: `${p.job_id}-${p.current_item}`, time: new Date().toLocaleTimeString(), status, message })
  if (activityLog.value.length > 100) {
    activityLog.value.splice(100)
  }
})

function resetActivityLog(): void {
  transferBreakdownLoadSeq++
  transferBreakdown.value = {}
  transferBreakdownError.value = null
  transferBreakdownJobId.value = null
  activityLog.value = []
  lastProgressCounts.failed = 0
  lastProgressCounts.skipped = 0
  lastProgressCounts.completed = 0
}

// Computed: Migration history from backend
const backendHistory = computed(() => migration.history.value.map(migration.formatHistoryItem))

// Computed: Combined history directly from backend (no mock fallback)
const combinedHistory = computed(() => backendHistory.value)

// Client-side pagination over the real history table
const historyPageSize = 10
const visibleHistoryCount = ref(historyPageSize)
const visibleHistory = computed(() => combinedHistory.value.slice(0, visibleHistoryCount.value))

const historyColumns: DataTableColumn<(typeof visibleHistory.value)[number]>[] = [
  { key: 'date', label: 'Date', align: 'left', cellClass: 'px-4 py-3 text-sm text-ink-2' },
  { key: 'migration', label: 'Migration', align: 'left', cellClass: 'px-4 py-3' },
  { key: 'content', label: 'Content', align: 'left', cellClass: 'px-4 py-3 text-sm text-ink-2' },
  { key: 'status', label: 'Status', align: 'left', cellClass: 'px-4 py-3' },
  { key: 'successRate', label: 'Success Rate', align: 'left', cellClass: 'px-4 py-3 text-sm text-ink-2' },
  { key: 'actions', label: 'Actions', align: 'right', cellClass: 'px-4 py-3' },
]

// Recent migrations dropdown: real, most recent history entries
const showRecentDropdown = ref(false)
const recentMigrations = computed(() => backendHistory.value.slice(0, 5))

async function loadOlderMigrations(): Promise<void> {
  await migration.loadOlderHistory()
  visibleHistoryCount.value += historyPageSize
}

// Computed: Templates from backend (no mock fallback)
const backendTemplates = computed(() => migration.templates.value)

// Handler: Open migration details modal (loads the real items of the job)
interface MigrationDetailsCard {
  id: string | number
  source: string
  dest: string
  source_account_id: number | null
  destination_account_id: number | null
  date: string
  totalCount: number
  successCount: number
  failedCount: number
  skippedCount: number
  errorMessage?: string | null
  status?: string
}

/** M-10/M-11: sin ejecutor; se puede reintentar, borrar o deshacer. */
function isTerminalMigration(status: string | null | undefined): boolean {
  return status === 'completed' || status === 'failed' || status === 'cancelled'
}

/**
 * M-06: los cinco estados reales; «Partial» sale de los conteos. Un trabajo
 * «completed» en que fallaron todas las filas se muestra como fallido.
 */
function historyStatus(mig: { status: string; failedCount: number; successCount: number; totalCount: number }): { label: string; tone: string } {
  switch (mig.status) {
    case 'pending': return { label: 'Pending', tone: 'bg-elevated text-ink-2' }
    case 'running': return { label: 'Running', tone: 'bg-accent-soft text-accent-ink' }
    case 'cancelled': return { label: 'Cancelled', tone: 'bg-elevated text-ink-2' }
    case 'failed': return { label: 'Failed', tone: 'bg-error/10 text-error' }
    case 'completed':
      if (mig.totalCount > 0 && mig.successCount === 0 && mig.failedCount > 0) return { label: 'Failed', tone: 'bg-error/10 text-error' }
      if (mig.failedCount > 0) return { label: 'Partial', tone: 'bg-warn/10 text-warn' }
      return { label: 'Completed', tone: 'bg-ok/10 text-ok' }
    default: return { label: mig.status, tone: 'bg-elevated text-ink-2' }
  }
}

const showDetailsModal = ref(false)
const selectedMigration = ref<MigrationDetailsCard | null>(null)
const isExportingUnmatched = ref(false)

function sanitizeExportSegment(value: string): string {
  return value.replace(/[^a-zA-Z0-9_-]+/g, '_').replace(/^_+|_+$/g, '') || 'migration'
}

async function exportUnmatchedCsv() {
  const job = selectedMigration.value
  if (!job?.id) return
  isExportingUnmatched.value = true
  try {
    const target = await toolsApi.pickSaveFilePath({
      title: 'Export unmatched items (.csv)',
      defaultPath: `unmatched-${sanitizeExportSegment(job.source)}-to-${sanitizeExportSegment(job.dest)}.csv`,
      filters: [{ name: 'CSV Report', extensions: ['csv'] }],
    })
    if (!target) return
    const res = await exportMigrationUnmatchedCsv(String(job.id), target.path, target.grantToken)
    toast.success(
      'Unmatched CSV exported',
      `${res.item_count} items (${res.failed_count} failed, ${res.skipped_count} skipped) saved to ${res.file_path}`,
    )
  } catch (error: unknown) {
    toast.error('Could not export unmatched CSV', formatActionError(error))
  } finally {
    isExportingUnmatched.value = false
  }
}
const showFailedTracks = ref(false)
const showSkippedTracks = ref(false)

// M07b (#426): journal of what the selected job wrote on the destination and
// the best-effort undo over it. The journal is read through the API wrapper,
// never with invoke from this view.
const migrationJournal = ref<MigrationJournalEntry[]>([])
const journalLoading = ref(false)
const undoBusy = ref(false)
const undoReport = ref<MigrationUndoReport | null>(null)

async function loadMigrationJournal(jobId: string): Promise<void> {
  journalLoading.value = true
  try {
    migrationJournal.value = await getMigrationJournal(jobId)
  } catch (e) {
    console.error('Failed to load migration journal:', e)
    migrationJournal.value = []
  } finally {
    journalLoading.value = false
  }
}

/** Rows a new undo can still attempt: created by the job, account present, not
 *  already removed or declared unsupported by the provider. */
const undoableJournal = computed(() => migrationJournal.value.filter(entry =>
  entry.preexistence === 'created'
  && entry.destination_account_id !== null
  && (entry.state === 'active' || entry.state === 'undo_failed')
))

const JOURNAL_COLLECTION_LABELS: Record<MigrationJournalCollection, string> = {
  tracks: 'Favorite track',
  albums: 'Favorite album',
  artists: 'Followed artist',
  playlists: 'Playlist',
  playlist_tracks: 'Playlist track',
}

function journalCollectionLabel(collection: MigrationJournalCollection): string {
  return JOURNAL_COLLECTION_LABELS[collection] ?? collection
}

function resolveMigrationAccountLabel(
  accountId: number | null | undefined,
  emptyFallback = 'default account',
  missingFallback = 'removed account',
): string {
  if (accountId === null || accountId === undefined) return emptyFallback
  const account = migrationAccounts.value.find(a => a.id === accountId)
  return account ? formatAccountLabel(account) : missingFallback
}

function formatMigrationErrorMessage(message: string | null | undefined, fallback: string): string {
  const trimmed = message?.trim()
  if (!trimmed) return fallback
  return trimmed
    .replace(/\baccount\s+(?:Some\(\d+\)|None\b)/g, 'account')
    .replace(/\bSome\(\d+\)/g, 'selected account')
    .replace(/\s{2,}/g, ' ')
    .trim()
}

function journalAccountLabel(entry: MigrationJournalEntry): string {
  return resolveMigrationAccountLabel(
    entry.destination_account_id,
    'account removed — not undoable',
    'removed account',
  )
}

/** Honest per-item state: a refusal or an unsupported collection is never
 *  shown as deleted. */
function journalStateLabel(entry: MigrationJournalEntry): string {
  if (entry.state === 'undone') return 'Removed'
  if (entry.state === 'undo_failed') return 'Not removed'
  if (entry.state === 'undo_unsupported') return 'Not supported'
  if (entry.preexistence === 'preexisting') return 'Already existed — kept'
  if (entry.preexistence === 'unknown') return 'Existing membership — kept'
  if (entry.destination_account_id === null) return 'Not undoable — account removed'
  return 'Created'
}

function journalStateClass(entry: MigrationJournalEntry): string {
  if (entry.state === 'undone') return 'bg-ok/10 text-ok'
  if (entry.state === 'undo_failed') return 'bg-error/10 text-error'
  if (entry.state === 'undo_unsupported') return 'bg-warn/10 text-warn'
  if (entry.preexistence === 'preexisting' || entry.preexistence === 'unknown') return 'bg-elevated text-ink-2'
  if (entry.destination_account_id === null) return 'bg-warn/10 text-warn'
  return 'bg-accent-soft text-accent'
}

async function handleUndoMigration(): Promise<void> {
  const jobId = selectedMigration.value?.id
  if (!jobId || undoBusy.value || undoableJournal.value.length === 0) return
  const count = undoableJournal.value.length
  const confirmed = await confirm(
    `Undo ${count} item(s) this migration created? Only objects created by this job are removed; anything that already existed stays. The provider may refuse some items, and those will be reported as not removed.`,
    { title: 'Undo Migration', variant: 'danger', confirmLabel: 'Undo' }
  )
  if (!confirmed) return

  undoBusy.value = true
  try {
    const report = await undoMigration(String(jobId))
    undoReport.value = report
    const notRemoved = report.failed + report.unsupported
    if (notRemoved > 0) {
      toast.warning('Undo partially applied', `${report.undone} removed, ${notRemoved} not removed by the provider.`)
    } else if (report.undone === 0) {
      toast.info('Nothing to undo', `${report.skipped_preexisting + report.skipped_unknown} item(s) kept because they already existed before the migration.`)
    } else {
      toast.success('Undo completed', `${report.undone} item(s) removed; ${report.skipped_preexisting + report.skipped_unknown} kept because they already existed.`)
    }
    await loadMigrationJournal(String(jobId))
  } catch (e) {
    undoReport.value = null
    toast.error('Undo failed', String(e))
  } finally {
    undoBusy.value = false
  }
}

function openMigrationDetails(mig: MigrationDetailsCard, options?: { expandFailed?: boolean }) {
  const expandFailed = options?.expandFailed ?? false
  detailsLimit.value = DETAILS_PAGE
  selectedMigration.value = mig
  showDetailsModal.value = true
  showFailedTracks.value = expandFailed
  showSkippedTracks.value = false
  showRecentDropdown.value = false
  migrationJournal.value = []
  undoReport.value = null
  if (mig.id) {
    migration.loadJobDetails(String(mig.id), { expandFailed })
    void loadMigrationJournal(String(mig.id))
  }
}

function openMultiSourceDetails(payload: MultiSourceDetailsPayload): void {
  const historyJob = migration.history.value.find(h => String(h.id) === String(payload.jobId))
  openMigrationDetails(
    {
      id: payload.jobId,
      source: payload.source,
      dest: payload.dest,
      source_account_id: payload.sourceAccountId,
      destination_account_id: payload.destinationAccountId,
      date: new Date().toLocaleString(),
      totalCount: payload.totalCount,
      successCount: payload.successCount,
      failedCount: payload.failedCount,
      skippedCount: payload.skippedCount,
      status: historyJob?.status ?? payload.status,
    },
    { expandFailed: payload.expandFailed },
  )
}

/** Open the details modal for the migration that just finished in the wizard. */
function openCurrentJobDetails(expandFailed: boolean): void {
  const jobId = completedJobIds.value[completedJobIds.value.length - 1] || migration.currentJobId.value
  if (!jobId) return
  // The route depends on the mode that ran the migration.
  const [source, dest] = assistantMode.value === 'service'
    ? [svcSource.value, svcDestination.value]
    : [sourceService.value, destinationServices.value[destinationServices.value.length - 1] || '']
  showFailedTracks.value = expandFailed
  showSkippedTracks.value = false
  const card: MigrationDetailsCard = {
    id: jobId,
    source,
    dest,
    source_account_id: assistantMode.value === 'service' ? svcSourceAccount.value : sourceAccount.value,
    destination_account_id: assistantMode.value === 'service' ? svcDestinationAccount.value : (destinationAccounts.value[dest] ?? null),
    date: new Date().toLocaleString(),
    totalCount: realProgress.value.total,
    successCount: realProgress.value.transferred,
    failedCount: realProgress.value.failed,
    skippedCount: realProgress.value.skipped,
    // M-11: Undo solo con el trabajo terminado; el historial manda si ya lo trae.
    status: (migration.history.value.find(h => String(h.id) === String(jobId))?.status) ?? migration.progress.status,
  }
  selectedMigration.value = card
  showDetailsModal.value = true
  detailsLimit.value = DETAILS_PAGE
  migrationJournal.value = []
  undoReport.value = null
  migration.loadJobDetails(String(jobId), { expandFailed })
  void loadMigrationJournal(String(jobId))
}

// Real failed/skipped/manual-matched items and exact SQL counts of the job shown in the details modal
const failedTracks = computed<MigrationItem[]>(() => migration.selectedJobFailedItems.value)
const skippedTracks = computed<MigrationItem[]>(() => migration.selectedJobSkippedItems.value)
const pendingMatches = computed<MigrationItem[]>(() => migration.selectedJobManualMatchedItems.value)

const failedTracksCount = computed<number>(() =>
  migration.selectedJobSummary.value?.failed ?? selectedMigration.value?.failedCount ?? 0
)
const skippedTracksCount = computed<number>(() =>
  migration.selectedJobSummary.value?.skipped ?? selectedMigration.value?.skippedCount ?? 0
)
const pendingMatchesCount = computed<number>(() =>
  migration.selectedJobSummary.value?.manual_matched ?? 0
)

// M-28: a 30k-item job must not render every row at once.
const DETAILS_PAGE = 100
const detailsLimit = ref(DETAILS_PAGE)
// Collapsed sections render no rows, so they have nothing to "show more" of.
const detailsHidden = computed(() => [
  showFailedTracks.value
    ? {
        total: failedTracksCount.value,
        loaded: migration.selectedJobFailedHasMore.value
          ? Math.min(detailsLimit.value, failedTracks.value.length)
          : detailsLimit.value,
      }
    : { total: 0, loaded: 0 },
  showSkippedTracks.value
    ? {
        total: skippedTracksCount.value,
        loaded: migration.selectedJobSkippedHasMore.value
          ? Math.min(detailsLimit.value, skippedTracks.value.length)
          : detailsLimit.value,
      }
    : { total: 0, loaded: 0 },
  {
    total: pendingMatchesCount.value,
    loaded: migration.selectedJobManualMatchedHasMore.value
      ? Math.min(detailsLimit.value, pendingMatches.value.length)
      : detailsLimit.value,
  },
  { total: migrationJournal.value.length, loaded: detailsLimit.value },
]
  .reduce((hidden, { total, loaded }) => hidden + Math.max(0, total - loaded), 0)
)

function toggleFailedTracks(): void {
  showFailedTracks.value = !showFailedTracks.value
  const jobId = selectedMigration.value?.id
  if (showFailedTracks.value && jobId && !migration.selectedJobFailedLoaded.value) {
    const pageLimit = Math.min(Math.max(detailsLimit.value, DETAILS_PAGE), 500)
    void migration.loadJobDetailsSection(String(jobId), 'failed', pageLimit, 0, false)
  }
}

function toggleSkippedTracks(): void {
  showSkippedTracks.value = !showSkippedTracks.value
  const jobId = selectedMigration.value?.id
  if (showSkippedTracks.value && jobId && !migration.selectedJobSkippedLoaded.value) {
    const pageLimit = Math.min(Math.max(detailsLimit.value, DETAILS_PAGE), 500)
    void migration.loadJobDetailsSection(String(jobId), 'skipped', pageLimit, 0, false)
  }
}

async function showMoreDetails(): Promise<void> {
  detailsLimit.value += DETAILS_PAGE
  const jobId = selectedMigration.value?.id
  if (!jobId) return
  const fetches: Promise<void>[] = []
  if (showFailedTracks.value && failedTracks.value.length < Math.min(failedTracksCount.value, detailsLimit.value) && migration.selectedJobFailedHasMore.value) {
    const fetchLimit = Math.min(Math.max(Math.min(failedTracksCount.value, detailsLimit.value) - failedTracks.value.length, DETAILS_PAGE), 500)
    fetches.push(migration.loadJobDetailsSection(String(jobId), 'failed', fetchLimit, failedTracks.value.length, true))
  }
  if (showSkippedTracks.value && skippedTracks.value.length < Math.min(skippedTracksCount.value, detailsLimit.value) && migration.selectedJobSkippedHasMore.value) {
    const fetchLimit = Math.min(Math.max(Math.min(skippedTracksCount.value, detailsLimit.value) - skippedTracks.value.length, DETAILS_PAGE), 500)
    fetches.push(migration.loadJobDetailsSection(String(jobId), 'skipped', fetchLimit, skippedTracks.value.length, true))
  }
  if (pendingMatches.value.length < Math.min(pendingMatchesCount.value, detailsLimit.value) && migration.selectedJobManualMatchedHasMore.value) {
    const fetchLimit = Math.min(Math.max(Math.min(pendingMatchesCount.value, detailsLimit.value) - pendingMatches.value.length, DETAILS_PAGE), 500)
    fetches.push(migration.loadJobDetailsSection(String(jobId), 'manual_matched', fetchLimit, pendingMatches.value.length, true))
  }
  if (fetches.length > 0) {
    await Promise.all(fetches)
  }
}

/** History row of a finished job, which is what Retry needs. */
function retryCardFor(jobId: string | number | undefined) {
  const job = migration.history.value.find(j => String(j.id) === String(jobId))
  return job && isTerminalMigration(job.status) ? migration.formatHistoryItem(job) : null
}
const detailsRetryCard = computed(() => retryCardFor(selectedMigration.value?.id))

// Handler: Delete migration job
async function handleDeleteMigration(jobId: string) {
  // M-10: la confirmación dice qué se pierde; el backend rechaza un trabajo en marcha.
  const confirmed = await confirm(
    'Delete this migration from the history? Its item list, its record of what it created on the destination (so Undo will no longer be possible) and your manual matches for it are deleted too. Nothing on the destination service changes.',
    { title: 'Delete Migration', variant: 'danger', confirmLabel: 'Delete' }
  )
  if (!confirmed) return
  try {
    await migration.deleteJob(jobId)
    toast.success('Migration deleted')
  } catch (err) {
    toast.error('Could not delete the migration', String((err as { message?: string })?.message ?? err))
  }
}

// Handler: Retry failed items (M-09)
const retryingJobId = ref<string | null>(null)
async function handleRetryMigration(mig: { id: string | number; dest: string; destination_account_id: number | null; failedCount: number; skippedCount: number }) {
  if (retryingJobId.value) return
  const destination = `${getServiceName(mig.dest)} (${resolveMigrationAccountLabel(mig.destination_account_id, 'default account', 'removed account')})`
  const confirmed = await confirm(
    `Retry the items of this migration that did not finish on ${destination}? This writes to that account again. Items skipped because no match was found are not searched again.`,
    { title: 'Retry failed items', confirmLabel: 'Retry' }
  )
  if (!confirmed) return
  retryingJobId.value = String(mig.id)
  try {
    const count = await migration.retryFailed(String(mig.id))
    if (count > 0) toast.success(`Retrying ${count} item${count === 1 ? '' : 's'} on ${destination}`)
    else toast.info('Nothing to retry', 'Every item of this migration already finished.')
  } catch (err) {
    toast.error('Could not retry the migration', String((err as { message?: string })?.message ?? err))
  } finally {
    retryingJobId.value = null
    if (showDetailsModal.value && String(selectedMigration.value?.id) === String(mig.id)) {
      await migration.refreshJobDetails(String(mig.id), {
        failedExpanded: showFailedTracks.value,
        skippedExpanded: showSkippedTracks.value,
        limit: detailsLimit.value,
      })
    }
  }
}

// Wizard state
const currentStep = ref(0)
const stepDirection = ref('slide-left')

// ========================
// ASSISTANT MODE (4.2): the service → service mode drives the migration
// engine directly with its own source/destination selection, independent of
// the transfer wizard's selection below.
// ========================

type AssistantMode = 'service' | 'transfer' | 'multi'

const assistantMode = ref<AssistantMode>('transfer')

const assistantModeDescription = computed(() => {
  if (assistantMode.value === 'service') {
    return 'Migrate your saved tracks, plus the albums, artists and playlists the destination supports, from one service to another with a real match preview.'
  }
  if (assistantMode.value === 'multi') {
    return 'Combine several source accounts into one destination: one dry-run-checked migration per source, run in series.'
  }
  return 'Configure a transfer with content selection and one migration per destination service.'
})

const svcStep = ref(0)
const svcSource = ref('')
const svcDestination = ref('')
const svcSourceAccount = ref<number | null>(null)
const svcDestinationAccount = ref<number | null>(null)
const svcSkipNotFound = ref(migration.defaultOptions.skip_unmatched)
const svcPreviewError = ref<string | null>(null)
const svcStarted = ref(false)
const svcComplete = ref(false)
const svcError = ref<string | null>(null)

const svcSteps = [
  { id: 'svc-source', label: 'Source' },
  { id: 'svc-destination', label: 'Destination' },
  { id: 'svc-review', label: 'Review' },
  { id: 'svc-migrate', label: 'Migrate' },
]

/** Switch assistant mode; each mode keeps its own selection and progress. */
const modeTabs = useTablist<AssistantMode>({
  tabs: () => {
    const disabled = transferRunning.value || transferStarted.value || svcStarted.value
    return [
      { value: 'service', disabled },
      { value: 'transfer', disabled },
      { value: 'multi', disabled },
    ]
  },
  active: assistantMode,
  onSelect: setAssistantMode,
  idPrefix: 'migration-mode',
})

function setAssistantMode(mode: AssistantMode): void {
  transferConfirmed.value = false
  if (mode !== assistantMode.value) {
    void migration.cancelPreview()
    // M-04: la vista previa y la revisión son de un modo y un par; no se
    // muestran en otro. Al volver, el paso de revisión se calcula de nuevo.
    migration.previewResult.value = null
    reviewItemsLoadSeq++
    reviewJob.value = null
    reviewSummary.value = null
    reviewItems.value = []
    reviewTotal.value = 0
    reviewHasMore.value = false
    reviewItemsError.value = null
    lastReviewTarget.value = null
    transferBreakdownLoadSeq++
    transferBreakdownError.value = null
    transferBreakdownJobId.value = null
    matchFilter.value = 'all'
    previewedPair.value = null
    svcPreviewedPair.value = null
    svcConfirmed.value = false
    if (currentStep.value >= 3) currentStep.value = 2
    if (svcStep.value >= 2) svcStep.value = 1
  }
  assistantMode.value = mode
}

const steps = [
  { id: 'source', label: 'Source' },
  { id: 'content', label: 'Content' },
  { id: 'destination', label: 'Destination' },
  { id: 'preview', label: 'Preview' },
  { id: 'transfer', label: 'Transfer' },
]

const activeSteps = computed(() => (assistantMode.value === 'service' ? svcSteps : steps))
const activeStepIndex = computed(() => (assistantMode.value === 'service' ? svcStep.value : currentStep.value))

const progressWidth = computed(() => {
  return `${(activeStepIndex.value / (activeSteps.value.length - 1)) * 100}%`
})

// Services: presentation metadata comes from serviceMetadata.ts; the grids
// themselves are data-driven (sources come from the backend's service statuses,
// destinations from the engine's supported-destination list intersected with connectivity).
interface ServiceCard {
  id: string
  name: string
  icon: string
  bgClass: string
}

function serviceCardMeta(serviceId: string): ServiceCard {
  const meta = getServiceMetadata(serviceId)
  return {
    id: serviceId,
    name: meta ? meta.displayName : serviceId,
    icon: getServiceMaterialIcon(serviceId, 'music_note'),
    bgClass: getServiceBgClass(serviceId),
  }
}

function getServiceName(serviceId: string): string {
  return serviceCardMeta(serviceId).name
}

/** Source choices: every service the backend reports, with real connectivity. */
const sourceServices = computed<ServiceCard[]>(() =>
  serviceStatuses.value.map(s => serviceCardMeta(s.name.toLowerCase()))
)

const supportedDestinationSet = computed(
  () => new Set(migration.supportedDestinations.value.map(d => d.toLowerCase()))
)

/** Destination choices: only the services the migration engine supports. */
const destinationChoices = computed<ServiceCard[]>(() =>
  serviceStatuses.value
    .map(s => s.name.toLowerCase())
    .filter(id => supportedDestinationSet.value.has(id))
    .map(serviceCardMeta)
)

const sourceService = ref<string>('')
const destinationServices = ref<string[]>([])
const sourceAccount = ref<number | null>(null)
const destinationAccounts = ref<Record<string, number | null>>({})

// M03b (#424): preflight del preview paginado. Un informe no listo bloquea el
// arranque con su motivo; sin informe (backend sin el contrato) se conserva el
// flujo previo para no inventar un veredicto.
const transferPreflight = ref<MigrationPreflightReport | null>(null)
const transferPreflightError = ref<string | null>(null)
const svcPreflight = ref<MigrationPreflightReport | null>(null)
const svcPreflightError = ref<string | null>(null)

function preflightBlockReason(report: MigrationPreflightReport | null, error: string | null): string | null {
  if (error) return error
  if (!report || report.ready) return null
  const reason = migrationPreflightReason(report)
  // A not-ready report with no issue must still read as a block, not "passed".
  return reason === 'preflight passed' ? 'the preflight reported the migration as not ready' : reason
}

const transferPreflightChecking = ref(false)
const svcPreflightChecking = ref(false)
const PREFLIGHT_CHECKING = 'The preflight check is still running.'

function onTransferPreflight(report: MigrationPreflightReport | null, error: string | null, checking = false): void {
  transferPreflightChecking.value = checking
  transferPreflight.value = report
  transferPreflightError.value = error
}

function onServicePreflight(report: MigrationPreflightReport | null, error: string | null, checking = false): void {
  svcPreflightChecking.value = checking
  svcPreflight.value = report
  svcPreflightError.value = error
}

const transferPreflightBlock = computed(() =>
  transferPreflightChecking.value ? PREFLIGHT_CHECKING : preflightBlockReason(transferPreflight.value, transferPreflightError.value)
)
const servicePreflightBlock = computed(() =>
  svcPreflightChecking.value ? PREFLIGHT_CHECKING : preflightBlockReason(svcPreflight.value, svcPreflightError.value)
)

/** Destinations the paginated preview and preflight receive in wizard mode. */
const transferPreviewDestinations = computed<MigrationPreviewDestination[]>(() =>
  destinationServices.value.map(service => ({
    service,
    accountId: destinationAccounts.value[service] ?? null
  }))
)

/** The service → service mode moves saved tracks to exactly one destination. */
const servicePreviewDestinations = computed<MigrationPreviewDestination[]>(() =>
  svcDestination.value
    ? [{ service: svcDestination.value, accountId: svcDestinationAccount.value }]
    : []
)

// Content types for migration (M-05). What is offered is decided by the
// backend capability matrix (M00): a collection card is only enabled when a
// supported destination declares it; the rest render as not available.
const MIGRATION_COLLECTION_BY_CONTENT: Record<string, string> = {
  favorites: 'tracks',
  playlists: 'playlists',
  albums: 'albums',
  artists: 'artists',
}

const CONTENT_LABELS: Record<string, string> = {
  tracks: 'Tracks',
  albums: 'Albums',
  artists: 'Artists',
  playlists: 'Playlists',
}

/** Matrix row per destination: the collections it declares, in wire order. */
const capabilityByService = computed(() => {
  const map = new Map<string, { collection: string; supported: boolean }[]>()
  for (const cap of migration.capabilities.value) {
    map.set(cap.service, cap.collections.map(cell => ({ collection: cell.collection, supported: cell.supported })))
  }
  return map
})

/** The universe of collections the migration flow tracks, in wire order. */
const MIGRATION_ALL_COLLECTIONS = ['tracks', 'albums', 'artists', 'playlists']

/** Every collection cell of one destination; unknown destinations declare nothing. */
function capabilitiesFor(serviceId: string): { collection: string; supported: boolean }[] {
  return capabilityByService.value.get(serviceId.toLowerCase()) ?? MIGRATION_ALL_COLLECTIONS.map(collection => ({ collection, supported: false }))
}

function destinationSupports(serviceId: string, collection: string): boolean {
  return capabilityByService.value
    .get(serviceId.toLowerCase())
    ?.some(cell => cell.collection === collection && cell.supported) ?? false
}

/** Collections the service → service mode carries (#873): the track favorites
 *  plus every other collection the destination declares, so the default job
 *  moves albums, artists and playlists too. A destination the matrix does not
 *  list keeps the favorites-only job. */
const serviceCollections = computed<string[]>(() => [
  'tracks',
  ...['albums', 'artists', 'playlists'].filter(collection =>
    svcDestination.value !== '' && destinationSupports(svcDestination.value, collection)),
])

/** Every content card the destinations declare, in wizard order. */
const ALL_CONTENT_IDS = ['favorites', 'playlists', 'albums', 'artists']

const contentTypes = computed(() => [
  { id: 'favorites', label: 'Favorites & Tracks', icon: 'favorite', description: 'Saved tracks and favorites', disabled: !collectionDeclaredAnywhere('tracks') },
  { id: 'playlists', label: 'Playlists', icon: 'queue_music', description: 'Playlists and playlist tracks', disabled: !collectionDeclaredAnywhere('playlists') },
  { id: 'albums', label: 'Favorite Albums', icon: 'album', description: 'Albums favorited on your source account', disabled: !collectionDeclaredAnywhere('albums') },
  { id: 'artists', label: 'Followed Artists', icon: 'person', description: 'Artists you follow on your source account', disabled: !collectionDeclaredAnywhere('artists') },
])

/** True when any destination in the matrix declares the collection. */
function collectionDeclaredAnywhere(collection: string): boolean {
  for (const cells of capabilityByService.value.values()) {
    if (cells.some(cell => cell.collection === collection && cell.supported)) return true
  }
  return false
}

// Everything is selected by default (#873); the wizard only narrows it to what
// the chosen destinations declare while the user has not picked content.
const selectedContent = ref<string[]>([...ALL_CONTENT_IDS])
const contentTouched = ref(false)

/** Content ids every chosen destination declares; all of them with no destination yet. */
function contentSupportedByDestinations(destinations: string[]): string[] {
  return ALL_CONTENT_IDS.filter(contentId => {
    const collection = MIGRATION_COLLECTION_BY_CONTENT[contentId]
    return collection !== undefined && destinations.every(dest => destinationSupports(dest, collection))
  })
}

/** Wire collections (M01) the selected content maps to, in selection order.
 * Playlists can be transferred standalone without forcing 'tracks'. */
const selectedCollections = computed(() => {
  return selectedContent.value
    .map(contentId => MIGRATION_COLLECTION_BY_CONTENT[contentId])
    .filter((collection): collection is string => Boolean(collection))
})

const step5ContentSummary = computed(() => {
  const labels = selectedContent.value.map(
    id => contentTypes.value.find(c => c.id === id)?.label ?? id
  )
  const collectionList = labels.length > 0 ? labels.join(', ') : 'none'
  const hasFavorites = selectedContent.value.includes('favorites')
  const hasPlaylists = selectedContent.value.includes('playlists')

  if (hasPlaylists && !hasFavorites) {
    return `Content selected: ${collectionList}. Selected playlists transfer independently without modifying destination favorite tracks. Preview counts include the selected collections (${collectionList}).`
  }
  if (hasPlaylists) {
    return `Content selected: ${collectionList}. Each selected collection, including playlists, transfers independently. Preview counts include the selected collections (${collectionList}).`
  }
  return `Content selected: ${collectionList}. Each selected collection is read and matched independently. Preview counts include the selected collections (${collectionList}).`
})

/** Selected content the chosen destinations do not declare (M00 gating). */
const capabilityConflicts = computed(() => {
  const conflicts: { contentId: string; destinations: string[] }[] = []
  for (const contentId of selectedContent.value) {
    const collection = MIGRATION_COLLECTION_BY_CONTENT[contentId]
    if (!collection) continue
    const destinations = destinationServices.value.filter(dest => !destinationSupports(dest, collection))
    if (destinations.length > 0) conflicts.push({ contentId, destinations })
  }
  return conflicts
})

function capabilityConflictText(): string {
  return capabilityConflicts.value
    .map(conflict => {
      const label = contentTypes.value.find(content => content.id === conflict.contentId)?.label ?? conflict.contentId
      return `${label} cannot be transferred to ${conflict.destinations.map(getServiceName).join(', ')}`
    })
    .join('; ')
}

// A selection the matrix does not declare anywhere cannot be started, even if
// it arrived through a template or a stale preselection (M00).
watch(migration.capabilities, (caps) => {
  selectedContent.value = selectedContent.value.filter(contentId => {
    const collection = MIGRATION_COLLECTION_BY_CONTENT[contentId]
    return collection !== undefined && caps.some(cap =>
      cap.collections.some(cell => cell.collection === collection && cell.supported))
  })
})

watch([destinationServices, migration.capabilities], ([destinations]) => {
  if (contentTouched.value || destinations.length === 0 || migration.capabilities.value.length === 0) return
  selectedContent.value = contentSupportedByDestinations(destinations)
}, { deep: true })

/** M-20: while a job writes, the wizard stays where it is. */
const transferRunning = computed(() =>
  migration.isStartingMigration.value
  || (transferStarted.value && !transferComplete.value)
  || (svcStarted.value && !svcComplete.value)
  || retryingJobId.value !== null
)

// Navigation
const canProceed = computed(() => {
  if (assistantMode.value === 'service') {
    switch (svcStep.value) {
      case 0: return svcSource.value !== '' && accountSelectionValid(svcSource.value, svcSourceAccount.value)
      case 1: return svcDestination.value !== '' && accountSelectionValid(svcDestination.value, svcDestinationAccount.value) && !unsafeSameServicePair(svcDestination.value, svcSource.value, svcSourceAccount.value, svcDestinationAccount.value)
      // The review step cannot advance into the job while preflight blocks it.
      // Nor while the dry run is still comparing tracks (#863).
      // M-03: a failed or stale preview no longer leads to Start.
      case 2: return servicePreflightBlock.value === null && !migration.isPreviewing.value && svcPreviewedPairMatches.value
      default: return true
    }
  }
  switch (currentStep.value) {
    case 0: return sourceService.value !== '' && accountSelectionValid(sourceService.value, sourceAccount.value)
    case 1: return selectedContent.value.length > 0
    case 2: return destinationServices.value.length > 0 && destinationServices.value.every(id => accountSelectionValid(id, destinationAccounts.value[id] ?? null)) && !destinationServices.value.some(id => unsafeSameServicePair(id, sourceService.value, sourceAccount.value, destinationAccounts.value[id] ?? null)) && capabilityConflicts.value.length === 0
    // A failed preflight on the preview step must not advance to the job.
    // Nor while the dry run is still comparing tracks (#863).
    case 3: return transferPreflightBlock.value === null && !migration.isPreviewing.value
    default: return true
  }
})

function nextStep() {
  if (transferRunning.value) return
  if (assistantMode.value === 'service') {
    if (svcStep.value < svcSteps.length - 1 && canProceed.value) {
      stepDirection.value = 'slide-left'
      svcStep.value++
      if (svcStep.value === 2) {
        // The report from a previous review must not gate the new one.
        svcPreflight.value = null
        svcPreflightError.value = null
        svcPreflightChecking.value = false
        loadServicePreview()
      }
    }
    return
  }
  if (currentStep.value < steps.length - 1 && canProceed.value) {
    stepDirection.value = 'slide-left'
    currentStep.value++
    if (currentStep.value === 3) {
      // The report from a previous review must not gate the new one.
      transferPreflight.value = null
      transferPreflightError.value = null
      transferPreflightChecking.value = false
      loadPreview()
    }
  }
}

function prevStep() {
  if (transferRunning.value) return
  // M-15: leaving the review step abandons its dry run.
  void migration.cancelPreview()
  if (assistantMode.value === 'service') {
    if (svcStep.value > 0) {
      stepDirection.value = 'slide-right'
      svcStep.value--
      // Coming back from the migration: the matches to review are the ones of
      // the job that just ran, which the refreshed history now reports. The
      // preview counts are left as loaded (re-matching costs real API calls).
      if (svcStep.value === 2) {
        loadReviewItems(svcSource.value, svcDestination.value)
      }
    }
    return
  }
  if (currentStep.value > 0) {
    stepDirection.value = 'slide-right'
    currentStep.value--
    if (currentStep.value === 3) {
      loadReviewItems(sourceService.value, destinationServices.value[0] || '')
    }
  }
}

function toggleContentType(id: string) {
  const contentType = contentTypes.value.find(c => c.id === id)
  if (!contentType || contentType.disabled) return
  contentTouched.value = true
  const idx = selectedContent.value.indexOf(id)
  if (idx >= 0) {
    selectedContent.value.splice(idx, 1)
  } else {
    selectedContent.value.push(id)
  }
}

function selectSvcSource(id: string) {
  if (!isConnected(id)) return
  svcSource.value = id
  svcSourceAccount.value = defaultAccount(id)
  svcDestination.value = ''
  svcDestinationAccount.value = null
}
function selectSvcDestination(id: string) {
  if (!isConnected(id) || (id === svcSource.value && (!selectedAccountExists(id, svcSourceAccount.value) || accountsForService(id).length <= 1))) return
  svcDestination.value = id
  svcDestinationAccount.value = defaultAccount(id)
  // Same-service transfers require two explicitly selected, distinct accounts.
  if (id === svcSource.value && svcDestinationAccount.value === svcSourceAccount.value) {
    svcDestinationAccount.value = accountsForService(id).find(a => a.id !== svcSourceAccount.value)?.id ?? null
  }
}
function selectTransferSource(id: string) {
  if (!isConnected(id)) return
  sourceService.value = id
  sourceAccount.value = defaultAccount(id)
  destinationServices.value = []
  destinationAccounts.value = {}
}

function toggleDestination(id: string) {
  if (id === sourceService.value && (!selectedAccountExists(id, sourceAccount.value) || accountsForService(id).length <= 1)) return
  if (!isConnected(id)) return
  const idx = destinationServices.value.indexOf(id)
  if (idx >= 0) {
    destinationServices.value.splice(idx, 1)
    delete destinationAccounts.value[id]
  } else {
    destinationServices.value.push(id)
    destinationAccounts.value[id] = defaultAccount(id)
    if (id === sourceService.value && destinationAccounts.value[id] === sourceAccount.value) {
      destinationAccounts.value[id] = accountsForService(id).find(a => a.id !== sourceAccount.value)?.id ?? null
    }
  }
}

const destinationNames = computed(() =>
  destinationServices.value.map(id => getServiceName(id)).join(', ') || 'your destination service(s)'
)

// Info panel
const showInfoPanel = ref(false)
const expandedInfo = ref<number[]>([])

const infoItems = [
  { id: 'matching', title: 'Matching process', content: 'Syncify uses ISRC codes (International Standard Recording Code) for precise track matching. When ISRC is unavailable, we use fuzzy matching on title, artist, and album. Each match is assigned a confidence score from 0-100%.' },
  { id: 'originals', title: 'What happens to originals', content: 'Your source service library is never modified. Migration only adds content to your destination services. Original favorites, playlists, and follows remain untouched.' },
  { id: 'duplicates', title: 'Handling duplicates', content: 'If a track already exists in your destination library, nothing is written for it and the summary counts it as "Already there". Playlists only add tracks that are not already in the playlist.' },
  { id: 'one-time-transfer', title: 'One-time transfer', content: 'A migration transfers what your source library holds when you start it. It does not repeat on a schedule: library sync only refreshes your library in Syncify. To move later additions, run the migration again; items already on the destination are not written twice.' },
]

function toggleInfoItem(index: number) {
  const idx = expandedInfo.value.indexOf(index)
  if (idx >= 0) {
    expandedInfo.value.splice(idx, 1)
  } else {
    expandedInfo.value.push(index)
  }
}

// ========================
// STEP 4: REAL MATCH PREVIEW
// ========================

const matchFilter = ref<'all' | 'matched' | 'review' | 'notfound'>('all')
const skipNotFound = ref(migration.defaultOptions.skip_unmatched)
const previewError = ref<string | null>(null)
const transferConfirmed = ref(false)
const previewedPair = ref<string | null>(null)
const pairKey = (source: string, sourceAccountId: number | null, dest: string, destAccountId: number | null) =>
  JSON.stringify([source, sourceAccountId, dest, destAccountId, [...selectedCollections.value].sort()])
const previewedPairMatches = (dest: string) =>
  previewedPair.value !== null && previewedPair.value === pairKey(sourceService.value, sourceAccount.value, dest, destinationAccounts.value[dest] ?? null) && migration.previewResult.value !== null
/** M-03: par revisado y confirmación del modo servicio → servicio. */
const svcPreviewedPair = ref<string | null>(null)
const svcConfirmed = ref(false)
const svcPreviewedPairMatches = computed(() =>
  svcPreviewedPair.value !== null &&
  svcPreviewedPair.value === pairKey(svcSource.value, svcSourceAccount.value, svcDestination.value, svcDestinationAccount.value) &&
  migration.previewResult.value !== null
)
const svcStartDisabledReason = computed(() => {
  if (migration.isPreviewing.value) return 'Comparing tracks…'
  if (!svcPreviewedPairMatches.value) {
    return svcPreviewError.value
      ? `No match preview yet: ${svcPreviewError.value}`
      : 'No match preview yet. Go back to the review step and wait for it to finish.'
  }
  if (!svcConfirmed.value) return 'Confirm the destination account above to start.'
  return undefined
})
/** M-22: a review decision moves one item between matched and unmatched. */
function applyReviewDecision(matchedDelta: number): void {
  const current = migration.previewResult.value
  if (!current || matchedDelta === 0) return
  const matched = Math.min(current.total_tracks, Math.max(0, current.matched_tracks + matchedDelta))
  migration.previewResult.value = { ...current, matched_tracks: matched, unmatched_tracks: current.total_tracks - matched }
}

const REVIEW_PAGE_SIZE = 25
const visibleReviewCount = ref(REVIEW_PAGE_SIZE)

const previewSummary = computed(() => {
  const r = migration.previewResult.value
  return {
    total: r ? r.total_tracks : null,
    matched: r ? r.matched_tracks : 0,
    unmatched: r ? r.unmatched_tracks : null,
  }
})

const matchedPercent = computed(() => {
  const { total, matched } = previewSummary.value
  return total && total > 0 ? Math.round((matched / total) * 100) : 0
})

const unmatchedPercent = computed(() => {
  const { total, unmatched } = previewSummary.value
  return total && total > 0 ? Math.round(((unmatched ?? 0) / total) * 100) : 0
})

const unmatchedCountDisplay = computed(() => previewSummary.value.unmatched ?? 0)

const previewPlaylists = computed(() => migration.previewResult.value?.playlists ?? [])

/**
 * What the review step really previews: preview_migration takes a single
 * destination, so with several services selected only the first one is
 * previewed here and each extra destination is matched when its own migration
 * runs. The copy names that destination instead of the whole selection.
 */
const previewedDestinationName = computed(() =>
  getServiceName(destinationServices.value[0] || '')
)

const previewDescription = computed(() => {
  const base = `The preview really matches your ${getServiceName(sourceService.value)} tracks against ${previewedDestinationName.value} (ISRC and metadata search) without adding anything`
  if (destinationServices.value.length > 1) {
    return `${base}. Only ${previewedDestinationName.value} has a dry run. The other selected destinations have no verified preview and cannot be started as a batch.`
  }
  return `${base}.`
})

/** The preview failure shown next to the indicator: backend reason plus the usual hint. */
function previewFailureText(): string {
  const detail = migration.previewFailure.value
  if (detail === 'Preview cancelled') return 'Preview cancelled. Retry to compare the tracks again.'
  const hint = 'Check that the destination service is connected and try again.'
  return detail ? `Could not load the match preview: ${detail} ${hint}` : `Could not load the match preview. ${hint}`
}

/** Only the newest dry-run request may write the view's preview state. */
let previewRequest = 0

/** Load the real preview from the backend when the wizard reaches step 4. */
async function loadPreview(): Promise<void> {
  previewError.value = null
  transferConfirmed.value = false
  previewedPair.value = null
  migration.previewResult.value = null
  const destination = destinationServices.value[0] || ''
  if (!accountSelectionValid(sourceService.value, sourceAccount.value) ||
      !accountSelectionValid(destination, destinationAccounts.value[destination] ?? null) ||
      unsafeSameServicePair(destination, sourceService.value, sourceAccount.value, destinationAccounts.value[destination] ?? null)) {
    previewError.value = 'Choose valid accounts; same-service migrations require two explicit, distinct accounts.'
    return
  }
  const request = ++previewRequest
  const result = await migration.preview(sourceService.value, destination, undefined, migration.defaultOptions, sourceAccount.value, destinationAccounts.value[destination] ?? null, selectedCollections.value)
  if (request !== previewRequest) return
  if (!result) {
    previewError.value = previewFailureText()
    return
  }
  previewedPair.value = pairKey(sourceService.value, sourceAccount.value, destination, destinationAccounts.value[destination] ?? null)
  await loadReviewItems(sourceService.value, destination)
}

/** Load the real preview for the service → service mode's review step. */
async function loadServicePreview(): Promise<void> {
  svcPreviewError.value = null
  if (!accountSelectionValid(svcSource.value, svcSourceAccount.value) ||
      !accountSelectionValid(svcDestination.value, svcDestinationAccount.value) ||
      unsafeSameServicePair(svcDestination.value, svcSource.value, svcSourceAccount.value, svcDestinationAccount.value)) {
    svcPreviewError.value = 'Choose valid accounts; same-service migrations require two explicit, distinct accounts.'
    return
  }
  svcPreviewedPair.value = null
  svcConfirmed.value = false
  const request = ++previewRequest
  const result = await migration.preview(svcSource.value, svcDestination.value, undefined, migration.defaultOptions, svcSourceAccount.value, svcDestinationAccount.value, serviceCollections.value)
  if (request !== previewRequest) return
  if (!result) {
    svcPreviewError.value = previewFailureText()
    return
  }
  svcPreviewedPair.value = pairKey(svcSource.value, svcSourceAccount.value, svcDestination.value, svcDestinationAccount.value)
  await loadReviewItems(svcSource.value, svcDestination.value)
}

/**
 * Real per-item review data: the migration items of the most recent job for
 * the given source → destination route. The backend creates migration items
 * only when a job runs, so this surfaces the last run's real matches instead
 * of inventing pre-start rows. Shared by both assistant modes.
 */
const reviewJob = ref<{ id: string; source_service: string; destination_service: string; source_account_id: number | null; destination_account_id: number | null } | null>(null)
const reviewSummary = ref<MigrationItemSummary | null>(null)
const reviewItems = ref<MigrationItem[]>([])
const reviewTotal = ref(0)
const reviewHasMore = ref(false)
const reviewItemsError = ref<string | null>(null)
const lastReviewTarget = ref<{ source: string; destination: string } | null>(null)
let reviewItemsLoadSeq = 0

function mapReviewFilter(filter: 'all' | 'matched' | 'review' | 'notfound'): MigrationItemFilter {
  switch (filter) {
    case 'matched':
      return 'matched'
    case 'review':
      return 'failed'
    case 'notfound':
      return 'skipped'
    default:
      return 'all'
  }
}

async function loadReviewItems(source: string, destination: string): Promise<void> {
  const seq = ++reviewItemsLoadSeq
  reviewJob.value = null
  reviewSummary.value = null
  reviewItems.value = []
  reviewTotal.value = 0
  reviewHasMore.value = false
  reviewItemsError.value = null
  lastReviewTarget.value = { source, destination }
  visibleReviewCount.value = REVIEW_PAGE_SIZE
  const sourceId = assistantMode.value === 'service' ? svcSourceAccount.value : sourceAccount.value
  const destinationId = assistantMode.value === 'service' ? svcDestinationAccount.value : (destinationAccounts.value[destination] ?? null)
  const job = migration.history.value.find(
    j => j.source_service === source && j.destination_service === destination
      && j.source_account_id === sourceId && j.destination_account_id === destinationId
  )
  if (!job) return
  try {
    const [summary, page] = await Promise.all([
      getMigrationItemSummary(job.id),
      getMigrationItemsPage(job.id, mapReviewFilter(matchFilter.value), REVIEW_PAGE_SIZE, 0),
    ])
    if (seq !== reviewItemsLoadSeq) return
    reviewJob.value = { id: job.id, source_service: job.source_service, destination_service: job.destination_service,
      source_account_id: job.source_account_id, destination_account_id: job.destination_account_id }
    reviewSummary.value = summary
    reviewItems.value = page.items
    reviewTotal.value = page.total
    reviewHasMore.value = page.has_more
  } catch (e) {
    if (seq !== reviewItemsLoadSeq) return
    reviewItemsError.value = reportActionError({
      title: 'Could not load migration review items',
      error: e,
      context: 'Failed to load review items:',
      retry: () => loadReviewItems(source, destination),
    }).message
  }
}

async function selectReviewFilter(filter: 'all' | 'matched' | 'review' | 'notfound'): Promise<void> {
  matchFilter.value = filter
  visibleReviewCount.value = REVIEW_PAGE_SIZE
  const job = reviewJob.value
  if (!job) return
  const seq = ++reviewItemsLoadSeq
  try {
    const page = await getMigrationItemsPage(job.id, mapReviewFilter(filter), REVIEW_PAGE_SIZE, 0)
    if (seq !== reviewItemsLoadSeq) return
    reviewItemsError.value = null
    reviewItems.value = page.items
    reviewTotal.value = page.total
    reviewHasMore.value = page.has_more
  } catch (e) {
    if (seq !== reviewItemsLoadSeq) return
    reviewItemsError.value = reportActionError({
      title: 'Could not load migration review items',
      error: e,
      context: 'Failed to load review items:',
      retry: () => selectReviewFilter(filter),
    }).message
  }
}

async function showMoreReviewItems(): Promise<void> {
  const prevVisible = visibleReviewCount.value
  const nextVisible = prevVisible + REVIEW_PAGE_SIZE
  visibleReviewCount.value = nextVisible
  const job = reviewJob.value
  if (!job || !reviewHasMore.value || reviewItems.value.length >= Math.min(reviewTotal.value, nextVisible)) {
    return
  }
  const seq = reviewItemsLoadSeq
  try {
    const page = await getMigrationItemsPage(
      job.id,
      mapReviewFilter(matchFilter.value),
      REVIEW_PAGE_SIZE,
      reviewItems.value.length,
    )
    if (seq !== reviewItemsLoadSeq) return
    reviewItemsError.value = null
    const seen = new Set(reviewItems.value.map(item => item.id))
    reviewItems.value = [...reviewItems.value, ...page.items.filter(item => !seen.has(item.id))]
    reviewTotal.value = page.total
    reviewHasMore.value = page.has_more
  } catch (e) {
    if (seq !== reviewItemsLoadSeq) return
    visibleReviewCount.value = prevVisible
    reviewItemsError.value = reportActionError({
      title: 'Could not load migration review items',
      error: e,
      context: 'Failed to load review items:',
      retry: () => showMoreReviewItems(),
    }).message
  }
}

function retryLoadReviewItems(): void {
  const target = lastReviewTarget.value
  if (target) {
    void loadReviewItems(target.source, target.destination)
  }
}

const visibleReviewItems = computed(() => reviewItems.value.slice(0, visibleReviewCount.value))

const matchFilterOptions = computed(() => {
  const summary = reviewSummary.value
  return [
    { id: 'all' as const, label: 'All', count: summary?.total ?? 0 },
    { id: 'matched' as const, label: 'Matched', count: summary?.matched ?? 0 },
    { id: 'review' as const, label: 'Needs Review', count: summary?.failed ?? 0 },
    { id: 'notfound' as const, label: 'Not Found', count: summary?.skipped ?? 0 },
  ]
})

// ========================
// STEP 5: REAL TRANSFER
// ========================

const transferStarted = ref(false)
const transferComplete = ref(false)
const transferError = ref<string | null>(null)
const completedJobIds = ref<string[]>([])

async function loadTransferBreakdown(jobId: string): Promise<void> {
  const seq = ++transferBreakdownLoadSeq
  transferBreakdownError.value = null
  transferBreakdownJobId.value = jobId
  try {
    const summary = await getMigrationItemSummary(jobId)
    if (seq !== transferBreakdownLoadSeq) return
    transferBreakdown.value = { ...summary.transferred_by_kind }
  } catch (e) {
    if (seq !== transferBreakdownLoadSeq) return
    transferBreakdown.value = {}
    transferBreakdownError.value = reportActionError({
      title: 'Could not load transfer breakdown',
      error: e,
      context: 'Failed to read the migration breakdown:',
      retry: () => loadTransferBreakdown(jobId),
    }).message
  }
}

function retryLoadTransferBreakdown(): void {
  if (transferBreakdownJobId.value) {
    void loadTransferBreakdown(transferBreakdownJobId.value)
  }
}

watch(() => [transferComplete.value || svcComplete.value, completedJobIds.value.length] as const, async ([done, count]) => {
  const jobId = completedJobIds.value[count - 1] ?? migration.progress.job_id
  if (!done || !jobId) return
  await loadTransferBreakdown(jobId)
})

watch(
  () => [
    assistantMode.value,
    sourceService.value,
    sourceAccount.value,
    destinationServices.value.join(','),
    svcSource.value,
    svcSourceAccount.value,
    svcDestination.value,
    svcDestinationAccount.value,
  ] as const,
  () => {
    reviewItemsLoadSeq++
    reviewItemsError.value = null
    transferBreakdownLoadSeq++
    transferBreakdownError.value = null
  },
)

const readyTrackCount = computed(() => {
  const total = previewSummary.value.total
  return total !== null ? `${total.toLocaleString()} tracks` : 'your library'
})

/**
 * Why Start Transfer is off (#863): the dry run is still comparing tracks,
 * failed, or never produced a result for the chosen account pair. Empty once a
 * current preview exists, so the button only refuses what the user can fix.
 */
const startDisabledReason = computed(() => {
  if (migration.isPreviewing.value) {
    const p = migration.previewProgress.value
    return p && p.total > 0
      ? `Comparing tracks… ${p.compared.toLocaleString('en-US')} / ${p.total.toLocaleString('en-US')}`
      : 'Comparing tracks…'
  }
  const destination = destinationServices.value[0]
  if (destination && !previewedPairMatches(destination)) {
    return previewError.value
      ? `No match preview yet: ${previewError.value}`
      : 'No match preview yet. Go back to “Review matches” and wait for it to finish.'
  }
  return ''
})

async function startTransfer(): Promise<void> {
  if (capabilityConflicts.value.length > 0) {
    transferError.value = `No transfer started. ${capabilityConflictText()} — the engine only starts collections its capability matrix declares.`
    return
  }
  if (transferPreflightBlock.value) {
    transferError.value = `No transfer started. ${transferPreflightBlock.value}`
    return
  }
  if (!sourceService.value || !accountSelectionValid(sourceService.value, sourceAccount.value) || destinationServices.value.length !== 1 ||
      destinationServices.value.some(id => !accountSelectionValid(id, destinationAccounts.value[id] ?? null) || unsafeSameServicePair(id, sourceService.value, sourceAccount.value, destinationAccounts.value[id] ?? null)) ||
      !transferConfirmed.value || !previewedPairMatches(destinationServices.value[0])) {
    transferError.value = 'No transfer started. Review a current dry run for exactly one destination account and confirm it explicitly.'
    return
  }

  transferError.value = null
  transferComplete.value = false
  transferStarted.value = true
  completedJobIds.value = []
  resetActivityLog()

  const options: MigrationOptions = {
    ...migration.defaultOptions,
    skip_unmatched: skipNotFound.value,
    create_playlists: selectedContent.value.includes('playlists'),
  }

  // One verified account pair per job; a multi-destination batch has no atomic preview/confirm API.
  const failedDestinations: string[] = []
  for (const dest of destinationServices.value) {
    if (migration.progress.status === 'cancelled') break
    const jobId = await migration.start(sourceService.value, dest, undefined, options, sourceAccount.value, destinationAccounts.value[dest] ?? null, selectedCollections.value)
    if (jobId) {
      completedJobIds.value.push(jobId)
    } else {
      failedDestinations.push(dest)
    }
  }

  if (migration.progress.status === 'cancelled') {
    transferStarted.value = false
    return
  }

  if (failedDestinations.length > 0) {
    // Surface the failure and return to the ready screen instead of hanging.
    transferStarted.value = false
    transferError.value = failedDestinations.length === destinationServices.value.length
      ? 'Could not start the migration. Make sure the destination service is connected and try again.'
      : `Could not start the migration to ${failedDestinations.join(', ')}. The other destinations were migrated.`
    return
  }

  transferComplete.value = true
  await migration.loadHistory()
}

async function cancelTransfer(): Promise<void> {
  const ok = await migration.cancel()
  if (ok) {
    transferStarted.value = false
    toast.info('Migration cancelled')
  } else {
    toast.error('Could not cancel the migration', 'No running migration was found')
  }
}

// ========================
// SERVICE → SERVICE MODE: start with real progress, cancel, reset
// ========================

async function startServiceMigration(): Promise<void> {
  if (!svcSource.value || !svcDestination.value || !accountSelectionValid(svcSource.value, svcSourceAccount.value) ||
      !accountSelectionValid(svcDestination.value, svcDestinationAccount.value) ||
      unsafeSameServicePair(svcDestination.value, svcSource.value, svcSourceAccount.value, svcDestinationAccount.value)) return
  if (servicePreflightBlock.value) {
    svcError.value = `No migration started. ${servicePreflightBlock.value}`
    return
  }
  if (!svcPreviewedPairMatches.value || !svcConfirmed.value) {
    svcError.value = 'No migration started. Review a current preview for this destination account and confirm it explicitly.'
    return
  }

  svcError.value = null
  svcComplete.value = false
  svcStarted.value = true
  completedJobIds.value = []
  resetActivityLog()

  const options: MigrationOptions = {
    ...migration.defaultOptions,
    skip_unmatched: svcSkipNotFound.value,
    // The service → service mode carries every collection the destination
    // declares (#873); playlists are created whenever it is one of them.
    create_playlists: serviceCollections.value.includes('playlists'),
  }

  const jobId = await migration.start(svcSource.value, svcDestination.value, undefined, options, svcSourceAccount.value, svcDestinationAccount.value, serviceCollections.value)

  if (migration.progress.status === 'cancelled') {
    // The user cancelled while the job ran; do not show a completed screen.
    svcStarted.value = false
    return
  }

  if (!jobId) {
    // Surface the failure and return to the ready screen instead of hanging.
    svcStarted.value = false
    svcError.value = migration.startError.value
      ? `Could not start the migration: ${migration.startError.value}`
      : 'Could not start the migration. Make sure the destination service is connected and try again.'
    return
  }

  completedJobIds.value = [jobId]
  svcComplete.value = true
  await migration.loadHistory()
}

async function cancelServiceMigration(): Promise<void> {
  const ok = await migration.cancel()
  if (ok) {
    svcStarted.value = false
    toast.info('Migration cancelled')
  } else {
    toast.error('Could not cancel the migration', 'No running migration was found')
  }
}

function resetServiceMode(): void {
  void migration.cancelPreview()
  svcPreviewedPair.value = null
  svcConfirmed.value = false
  svcStep.value = 0
  svcSource.value = ''
  svcDestination.value = ''
  svcSourceAccount.value = null
  svcDestinationAccount.value = null
  svcSkipNotFound.value = migration.defaultOptions.skip_unmatched
  svcPreviewError.value = null
  svcStarted.value = false
  svcComplete.value = false
  svcError.value = null
  completedJobIds.value = []
  matchFilter.value = 'all'
  reviewItemsLoadSeq++
  reviewJob.value = null
  reviewSummary.value = null
  reviewItems.value = []
  reviewTotal.value = 0
  reviewHasMore.value = false
  reviewItemsError.value = null
  lastReviewTarget.value = null
  visibleReviewCount.value = REVIEW_PAGE_SIZE
  resetActivityLog()
}

function resetWizard() {
  void migration.cancelPreview()
  currentStep.value = 0
  stepDirection.value = 'slide-left'
  sourceService.value = ''
  destinationServices.value = []
  sourceAccount.value = null
  destinationAccounts.value = {}
  selectedContent.value = [...ALL_CONTENT_IDS]
  contentTouched.value = false
  transferStarted.value = false
  transferComplete.value = false
  transferError.value = null
  completedJobIds.value = []
  matchFilter.value = 'all'
  reviewItemsLoadSeq++
  reviewJob.value = null
  reviewSummary.value = null
  reviewItems.value = []
  reviewTotal.value = 0
  reviewHasMore.value = false
  reviewItemsError.value = null
  lastReviewTarget.value = null
  visibleReviewCount.value = REVIEW_PAGE_SIZE
  previewError.value = null
  skipNotFound.value = migration.defaultOptions.skip_unmatched
  resetActivityLog()
}

// ========================
// MANUAL MATCH MODAL (real search + match)
// ========================

const showManualMatchModal = ref(false)
const manualMatchTarget = ref<MigrationItem | null>(null)
const manualMatchAccountId = ref<number | null>(null)
const manualMatchService = ref('')
const manualSearchQuery = ref('')
const manualSearchPerformed = ref(false)
const lastManualQuery = ref('')

const manualMatchBusy = ref(false)
const manualMatchMessage = ref<string | null>(null)

function openManualMatch(item: MigrationItem, service: string): void {
  const job = migration.history.value.find(j => j.id === item.job_id)
    ?? (migration.selectedJob.value?.id === item.job_id ? migration.selectedJob.value : null)
  // Never search or attach a match without the owning job's destination scope.
  if (!job || job.destination_service !== service || job.destination_account_id === null) return
  manualMatchAccountId.value = job.destination_account_id
  manualMatchTarget.value = item
  manualMatchService.value = service || destinationServices.value[0] || ''
  manualSearchQuery.value = [item.source_track_title, item.source_track_artist].filter(Boolean).join(' ')
  migration.resetSearch()
  manualSearchPerformed.value = false
  manualMatchMessage.value = null
  showManualMatchModal.value = true
}

function closeManualMatch(): void {
  showManualMatchModal.value = false
  manualMatchTarget.value = null
  manualMatchAccountId.value = null
  migration.resetSearch()
}

async function runManualSearch(): Promise<void> {
  if (!manualSearchQuery.value.trim() || !manualMatchService.value || migration.isSearching.value) return
  manualSearchPerformed.value = true
  manualMatchMessage.value = null
  lastManualQuery.value = manualSearchQuery.value.trim()
  // A historical item must never be searched with today's selected account.
  await migration.searchTracks(manualMatchService.value, manualSearchQuery.value, manualMatchAccountId.value)
}

async function applyManualMatch(result: DestinationTrackMatch): Promise<void> {
  if (!manualMatchTarget.value || !migration.history.value.some(j =>
    j.id === manualMatchTarget.value?.job_id && j.destination_service === manualMatchService.value
      && j.destination_account_id !== null && j.destination_account_id === manualMatchAccountId.value
  ) && !(migration.selectedJob.value?.id === manualMatchTarget.value.job_id
    && migration.selectedJob.value.destination_service === manualMatchService.value
    && migration.selectedJob.value.destination_account_id !== null
    && migration.selectedJob.value.destination_account_id === manualMatchAccountId.value)) return
  manualMatchBusy.value = true
  manualMatchMessage.value = null
  const ok = await migration.matchItem(manualMatchTarget.value.id, result.track_id)
  manualMatchBusy.value = false

  if (ok) {
    // M-21: saving a match writes nothing on the destination; say so.
    const jobId = manualMatchTarget.value.job_id
    const card = retryCardFor(jobId)
    toast.notify({
      type: 'info',
      category: 'system',
      batchKey: `migration:manual-match:${manualMatchTarget.value.id}`,
      title: 'Match saved, not written yet',
      description: `"${result.title}" for "${manualMatchTarget.value.source_track_title}". Nothing was written to ${getServiceName(manualMatchService.value)} yet; the next migration on this route writes it.`,
      actions: card ? [{ label: 'Retry now', primary: true, handler: () => handleRetryMigration(card) }] : undefined,
    })
    // Refresh only the lightweight summary counts and currently visible pages
    const refreshes: Promise<void>[] = []
    if (reviewJob.value) {
      const activeReviewJobId = reviewJob.value.id
      const seq = ++reviewItemsLoadSeq
      const reviewLimit = Math.min(Math.max(visibleReviewCount.value, REVIEW_PAGE_SIZE), 500)
      refreshes.push(
        Promise.all([
          getMigrationItemSummary(activeReviewJobId),
          getMigrationItemsPage(activeReviewJobId, mapReviewFilter(matchFilter.value), reviewLimit, 0),
        ]).then(([summary, page]) => {
          if (seq !== reviewItemsLoadSeq) return
          reviewSummary.value = summary
          reviewItems.value = page.items
          reviewTotal.value = page.total
          reviewHasMore.value = page.has_more
        })
      )
    }
    if (showDetailsModal.value && selectedMigration.value?.id) {
      refreshes.push(
        migration.refreshJobDetails(String(selectedMigration.value.id), {
          failedExpanded: showFailedTracks.value,
          skippedExpanded: showSkippedTracks.value,
          limit: detailsLimit.value,
        })
      )
    }
    if (refreshes.length > 0) {
      await Promise.all(refreshes)
    }
    closeManualMatch()
  } else {
    manualMatchMessage.value = 'Could not save the match. Try again.'
  }
}

// ========================
// SAVED TEMPLATES
// ========================

const showSaveTemplateModal = ref(false)
const newTemplateName = ref('')
const isSavingTemplate = ref(false)
const templateScheduleEnabled = ref(false)
const templateScheduleCadence = ref<'daily' | 'weekly' | 'custom'>('daily')
const templateScheduleCustomHours = ref(24)
const templateSchedulePlaylistIds = ref<string[] | null>(null)
const templatePlaylistScopeMode = ref<'all' | 'selected'>('all')
const templatePlaylistSearch = ref('')
const sourcePlaylists = ref<Playlist[]>([])
const sourcePlaylistsLoading = ref(false)
const sourcePlaylistsError = ref<string | null>(null)
const initialDataLoaded = ref(false)
const pendingEditTemplateId = ref<number | null>(null)

function playlistServiceId(playlist: Playlist): string {
  return playlist.service_playlist_id || playlist.source_id || ''
}

const filteredSourcePlaylists = computed(() => {
  const service = sourceService.value.toLowerCase()
  if (!service) return []
  const query = templatePlaylistSearch.value.trim().toLowerCase()
  return sourcePlaylists.value.filter(playlist => {
    if (playlist.is_smart) return false
    const externalId = playlistServiceId(playlist)
    if (!externalId) return false
    const playlistService = (playlist.source_service ?? playlist.service_name ?? '').toLowerCase()
    if (playlistService !== service) return false
    if (sourceAccount.value !== null && playlist.account_id !== undefined) {
      if (playlist.account_id !== sourceAccount.value) return false
    }
    if (query && !playlist.name.toLowerCase().includes(query)) return false
    return true
  })
})

const selectedTemplatePlaylistCount = computed(() => templateSchedulePlaylistIds.value?.length ?? 0)

function isTemplatePlaylistSelected(servicePlaylistId: string): boolean {
  return (templateSchedulePlaylistIds.value ?? []).includes(servicePlaylistId)
}

function toggleTemplatePlaylist(servicePlaylistId: string): void {
  const current = new Set(templateSchedulePlaylistIds.value ?? [])
  if (current.has(servicePlaylistId)) {
    current.delete(servicePlaylistId)
  } else {
    current.add(servicePlaylistId)
  }
  templateSchedulePlaylistIds.value = Array.from(current)
}

function selectAllFilteredTemplatePlaylists(): void {
  const current = new Set(templateSchedulePlaylistIds.value ?? [])
  for (const playlist of filteredSourcePlaylists.value) {
    const externalId = playlistServiceId(playlist)
    if (externalId) current.add(externalId)
  }
  templateSchedulePlaylistIds.value = Array.from(current)
}

function clearSelectedTemplatePlaylists(): void {
  templateSchedulePlaylistIds.value = []
}

async function loadTemplateSourcePlaylists(): Promise<void> {
  if (sourcePlaylistsLoading.value) return
  sourcePlaylistsLoading.value = true
  sourcePlaylistsError.value = null
  try {
    sourcePlaylists.value = await getPlaylists()
  } catch (err) {
    sourcePlaylistsError.value = `Could not load source playlists: ${formatActionError(err)}`
  } finally {
    sourcePlaylistsLoading.value = false
  }
}

watch(templatePlaylistScopeMode, (mode) => {
  if (mode === 'all') {
    templateSchedulePlaylistIds.value = null
  } else {
    if (templateSchedulePlaylistIds.value === null) {
      templateSchedulePlaylistIds.value = []
    }
    if (showSaveTemplateModal.value) {
      void loadTemplateSourcePlaylists()
    }
  }
})

watch(templateScheduleEnabled, (enabled) => {
  if (enabled && showSaveTemplateModal.value && templatePlaylistScopeMode.value === 'selected') {
    void loadTemplateSourcePlaylists()
  }
})

function tryOpenPendingEditTemplate(): void {
  if (pendingEditTemplateId.value === null || !initialDataLoaded.value) return
  const targetId = pendingEditTemplateId.value
  pendingEditTemplateId.value = null
  const found = migration.templates.value.find(template => template.id === targetId)
  if (!found) return
  if (transferRunning.value) {
    toast.error('Cannot edit the preset', 'Wait for the running transfer to finish.')
    return
  }
  editTemplate(found)
}

useRouteQuery(
  'editTemplate',
  async (rawId) => {
    const id = Number(rawId)
    if (!Number.isInteger(id) || id <= 0) return
    pendingEditTemplateId.value = id
    if (initialDataLoaded.value) {
      await migration.loadTemplates()
      tryOpenPendingEditTemplate()
    }
  },
  { consume: true },
)

function formatTemplateScheduleLabel(hours?: number | null): string {
  const effective = typeof hours === 'number' && hours >= 1 ? hours : 24
  if (effective === 24) return 'Daily sync'
  if (effective === 168) return 'Weekly sync'
  return `Every ${effective}h`
}

function resolveTemplateScheduleHours(): number | null {
  if (!templateScheduleEnabled.value) return null
  if (templateScheduleCadence.value === 'daily') return 24
  if (templateScheduleCadence.value === 'weekly') return 168
  const parsed = Number(templateScheduleCustomHours.value)
  if (!Number.isFinite(parsed) || parsed < 1) return 1
  return Math.floor(parsed)
}

function scrollToTemplates(): void {
  document.getElementById('saved-templates')?.scrollIntoView({ behavior: 'smooth' })
}

function openSaveTemplateModal(): void {
  newTemplateName.value = ''
  templateScheduleEnabled.value = false
  templateScheduleCadence.value = 'daily'
  templateScheduleCustomHours.value = 24
  templatePlaylistScopeMode.value = 'all'
  templatePlaylistSearch.value = ''
  templateSchedulePlaylistIds.value = null
  sourcePlaylistsError.value = null
  showSaveTemplateModal.value = true
}

/** Load a real backend template into the wizard. */
function useTemplate(template: MigrationTemplate): void {
  if (transferRunning.value) return
  void migration.cancelPreview()
  // A finished run's summary does not belong to the loaded preset.
  transferStarted.value = false
  transferComplete.value = false
  let options: Partial<MigrationOptions> & { content?: unknown; destinations?: unknown; source_account_id?: unknown; destination_accounts?: unknown } = {}
  try {
    options = JSON.parse(template.options) || {}
  } catch {
    options = {}
  }
  sourceService.value = template.source_service.toLowerCase()
  const savedDestinations = Array.isArray(options.destinations)
    ? options.destinations.filter((d): d is string => typeof d === 'string').map(d => d.toLowerCase())
    : []
  destinationServices.value = savedDestinations.length > 0 ? savedDestinations : [template.destination_service.toLowerCase()]
  // M-02: se restauran las cuentas guardadas; si una ya no existe se avisa y
  // se deja vacía para que el usuario la elija, en vez de cambiarla sin decirlo.
  const missingAccounts: string[] = []
  const savedAccount = (service: string, id: unknown): number | null => {
    if (typeof id !== 'number') return defaultAccount(service)
    if (accountsForService(service).some(a => a.id === id)) return id
    missingAccounts.push(getServiceName(service))
    return null
  }
  sourceAccount.value = savedAccount(sourceService.value, options.source_account_id)
  const savedDestAccounts = (options.destination_accounts && typeof options.destination_accounts === 'object')
    ? options.destination_accounts as Record<string, unknown>
    : {}
  destinationAccounts.value = Object.fromEntries(destinationServices.value.map(d => [d, savedAccount(d, savedDestAccounts[d])]))
  if (destinationServices.value.includes(sourceService.value) && destinationAccounts.value[sourceService.value] === sourceAccount.value && sourceAccount.value !== null) {
    destinationAccounts.value[sourceService.value] = accountsForService(sourceService.value).find(a => a.id !== sourceAccount.value)?.id ?? null
  }
  if (typeof options.skip_unmatched === 'boolean') skipNotFound.value = options.skip_unmatched
  const savedContent = Array.isArray(options.content)
    ? options.content.filter((c): c is string => typeof c === 'string')
    : []
  selectedContent.value = (savedContent.length > 0
    ? savedContent
    : options.create_playlists ? ['favorites', 'playlists'] : ['favorites']) as typeof selectedContent.value
  contentTouched.value = true
  // Templates store a transfer-wizard selection: show that mode.
  assistantMode.value = 'transfer'
  currentStep.value = 0
  if (missingAccounts.length > 0) {
    toast.warning('Template loaded with missing accounts', `The saved ${missingAccounts.join(', ')} account is no longer connected. Choose an account before continuing.`)
  } else {
    toast.info('Template loaded', `"${template.name}" applied to the wizard`)
  }
}

/** Edit: load the template into the wizard and pre-fill the save dialog (same name updates it). */
function editTemplate(template: MigrationTemplate): void {
  if (transferRunning.value) return
  useTemplate(template)
  newTemplateName.value = template.name
  templateScheduleEnabled.value = template.schedule_enabled === true
  const hours = template.schedule_interval_hours ?? 24
  if (hours === 24) {
    templateScheduleCadence.value = 'daily'
    templateScheduleCustomHours.value = 24
  } else if (hours === 168) {
    templateScheduleCadence.value = 'weekly'
    templateScheduleCustomHours.value = 168
  } else {
    templateScheduleCadence.value = 'custom'
    templateScheduleCustomHours.value = hours >= 1 ? hours : 24
  }
  let parsedPlaylistIds: string[] | null = null
  if (template.playlist_ids) {
    try {
      const parsed = JSON.parse(template.playlist_ids)
      const validIds = Array.isArray(parsed)
        ? parsed.filter((id): id is string => typeof id === 'string' && id.length > 0)
        : []
      parsedPlaylistIds = validIds.length > 0 ? validIds : null
    } catch {
      parsedPlaylistIds = null
    }
  }
  templatePlaylistSearch.value = ''
  sourcePlaylistsError.value = null
  templatePlaylistScopeMode.value = parsedPlaylistIds ? 'selected' : 'all'
  templateSchedulePlaylistIds.value = parsedPlaylistIds
  showSaveTemplateModal.value = true
  if (templateScheduleEnabled.value && parsedPlaylistIds) {
    void loadTemplateSourcePlaylists()
  }
}

async function saveTemplate(): Promise<void> {
  if (!sourceService.value || destinationServices.value.length === 0) {
    toast.error('Cannot save the template', 'Select a source and a destination service in the wizard first.')
    return
  }
  const primaryDestination = destinationServices.value[0]
  isSavingTemplate.value = true
  // A paused preset keeps its playlist scope: resuming does not restore it.
  const effectivePlaylistIds =
    templatePlaylistScopeMode.value === 'selected' &&
    templateSchedulePlaylistIds.value &&
    templateSchedulePlaylistIds.value.length > 0
      ? templateSchedulePlaylistIds.value
      : null
  const ok = await migration.saveTemplate(
    newTemplateName.value.trim() || 'New Template',
    `Source: ${sourceService.value}, Content: ${selectedContent.value.join(', ')}`,
    sourceService.value,
    primaryDestination,
    {
      ...migration.defaultOptions,
      create_playlists: templateScheduleEnabled.value || selectedContent.value.includes('playlists'),
      merge_existing: templateScheduleEnabled.value || migration.defaultOptions.merge_existing,
      // M-02: el «Skip not found» que el usuario eligió, no el valor por defecto.
      skip_unmatched: skipNotFound.value,
      // Pruebas v0.6.6: el preset guarda la selección entera (qué contenido
      // y todos los destinos), no solo «con o sin playlists» y el primero.
      content: [...selectedContent.value],
      destinations: [...destinationServices.value],
      // M-02: las cuentas, para que un preset Qobuz → Qobuz no se invierta.
      source_account_id: sourceAccount.value,
      destination_accounts: { ...destinationAccounts.value },
    } as MigrationOptions,
    {
      schedule_enabled: templateScheduleEnabled.value,
      schedule_interval_hours: resolveTemplateScheduleHours(),
      source_account_id: sourceAccount.value,
      destination_account_id: destinationAccounts.value[primaryDestination] ?? null,
      playlist_ids: effectivePlaylistIds,
    }
  )
  isSavingTemplate.value = false
  if (ok) {
    showSaveTemplateModal.value = false
    newTemplateName.value = ''
    toast.success('Template saved')
  } else {
    toast.error('Could not save the template')
  }
}

async function handleDeleteTemplate(templateId: number) {
  // R13: unified in-app confirmation (previously the native window.confirm).
  const confirmed = await confirm('Are you sure you want to delete this template?', {
    title: 'Delete Template',
    variant: 'danger',
    confirmLabel: 'Delete'
  })
  if (!confirmed) return
  const ok = await migration.deleteTemplate(templateId)
  if (ok) {
    toast.success('Template deleted')
  } else {
    toast.error('Could not delete the template')
  }
}
</script>

<style scoped>
.custom-scrollbar::-webkit-scrollbar {
  width: 8px;
  height: 8px;
}

.custom-scrollbar::-webkit-scrollbar-track {
  background: transparent;
}

.custom-scrollbar::-webkit-scrollbar-thumb {
  background: rgba(128, 128, 128, 0.3);
  border-radius: 4px;
}

.custom-scrollbar::-webkit-scrollbar-thumb:hover {
  background: rgba(128, 128, 128, 0.5);
}

/* Slide transitions */
.slide-left-enter-active,
.slide-left-leave-active,
.slide-right-enter-active,
.slide-right-leave-active {
  transition: all 0.3s ease;
}

.slide-left-enter-from {
  opacity: 0;
  transform: translateX(30px);
}
.slide-left-leave-to {
  opacity: 0;
  transform: translateX(-30px);
}

.slide-right-enter-from {
  opacity: 0;
  transform: translateX(-30px);
}
.slide-right-leave-to {
  opacity: 0;
  transform: translateX(30px);
}

/* Expand transition */
.expand-enter-active,
.expand-leave-active {
  transition: all 0.3s ease;
  overflow: hidden;
}
.expand-enter-from,
.expand-leave-to {
  opacity: 0;
  max-height: 0;
}
.expand-enter-to,
.expand-leave-from {
  opacity: 1;
  max-height: 500px;
}

/* Fade transition (modals) */
.fade-enter-active,
.fade-leave-active {
  transition: opacity 0.2s ease;
}
.fade-enter-from,
.fade-leave-to {
  opacity: 0;
}

/* X-42: service cards and wizard spacing follow #page-content width. */
.service-grid {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
}

@container page-content (max-width: 959px) {
  .service-grid {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
}

@container page-content (max-width: 559px) {
  .service-grid {
    grid-template-columns: minmax(0, 1fr);
  }

  .assistant-mode,
  .step-progress {
    padding-inline: var(--space-4);
  }

  [data-testid="svc-safety-review"],
  [data-testid="transfer-safety-review"] {
    margin-inline: var(--space-4);
  }
}

/* Service card hover effect */
.service-card:not(:disabled):hover {
  transform: translateY(-2px);
}

/* Content card hover effect */
.content-card:not(:disabled):hover {
  transform: translateY(-2px);
}

</style>
