<template>
  <BaseModal
    :open="modelValue"
    title="Report a bug or send feedback"
    subtitle="Saved as files on this computer. Syncify does not send them anywhere."
    :icon="ICONS.status.debug"
    :persistent="submitting"
    close-label="Close"
    data-testid="user-reports-modal"
    @close="requestClose"
  >
    <div class="flex flex-col gap-4">
      <!-- Mode switch -->
      <div role="tablist" aria-label="Report type" class="view-tabs self-start" @keydown="reportTabs.onKeydown">
        <button
          type="button"
          class="view-tab"
          data-testid="user-reports-tab-bug"
          v-bind="reportTabs.getTabAttrs('bug')"
          :data-autofocus="mode === 'bug' || undefined"
          @click="switchMode('bug')"
        >
          <AppIcon :name="ICONS.status.debug" size="sm" />
          Bug report
        </button>
        <button
          type="button"
          class="view-tab"
          data-testid="user-reports-tab-feedback"
          v-bind="reportTabs.getTabAttrs('feedback')"
          :data-autofocus="mode === 'feedback' || undefined"
          @click="switchMode('feedback')"
        >
          <AppIcon :name="ICONS.action.feedback" size="sm" />
          Feedback
        </button>
      </div>

      <div v-bind="reportTabs.getPanelAttrs(mode)" class="flex flex-col gap-4">
      <!-- Saved confirmation -->
      <div v-if="savedPath" data-testid="user-reports-saved" class="notice-banner is-ok">
        <AppIcon :name="ICONS.status.success" size="md" />
        <div class="min-w-0">
          <p class="text-sm font-medium text-ink">{{ savedTitle }}</p>
          <p class="mt-1 text-xs text-ink-2">Written to your Syncify reports folder:</p>
          <p class="mt-1 break-all font-mono text-xs text-ink" data-testid="user-reports-saved-path">
            {{ savedPath }}
          </p>
        </div>
      </div>

      <template v-else>
        <!-- Bug report form -->
        <template v-if="mode === 'bug'">
          <div>
            <label for="user-reports-bug-message" class="form-label">What went wrong?</label>
            <textarea
              id="user-reports-bug-message"
              v-model="bugMessage"
              data-testid="user-reports-bug-message"
              rows="4"
              :disabled="submitting"
              aria-required="true"
              :aria-invalid="bugMessageField.ariaInvalid.value"
              :aria-describedby="bugMessageField.describedBy.value"
              placeholder="Describe the bug you found..."
              :class="['form-field', { 'border-error': bugMessageField.isInvalid.value }]"
            ></textarea>
          </div>

          <div>
            <label for="user-reports-bug-steps" class="form-label">
              Steps to reproduce <span class="font-normal text-ink-3">(optional)</span>
            </label>
            <textarea
              id="user-reports-bug-steps"
              v-model="bugSteps"
              data-testid="user-reports-bug-steps"
              rows="3"
              :disabled="submitting"
              placeholder="1. Open the library&#10;2. Click sync"
              class="form-field"
            ></textarea>
          </div>

          <label for="user-reports-attach-logs" class="form-check cursor-pointer items-start rounded-xl border border-line bg-elevated p-3">
            <input
              id="user-reports-attach-logs"
              v-model="attachLogs"
              data-testid="user-reports-attach-logs"
              type="checkbox"
              :disabled="submitting"
              class="mt-0.5"
            />
            <span class="min-w-0">
              <span class="block text-sm font-medium text-ink">Attach the system log</span>
              <span class="form-hint block">
                The sanitized in-memory log is written inside the report file on this computer. It is
                never uploaded, but it can contain file names of your library, so uncheck it if you
                prefer not to share them.
              </span>
            </span>
          </label>
        </template>

        <!-- Feedback form -->
        <template v-else>
          <div>
            <label for="user-reports-feedback-type" class="form-label">Type</label>
            <select
              id="user-reports-feedback-type"
              v-model="feedbackType"
              data-testid="user-reports-feedback-type"
              :disabled="submitting"
              class="form-field"
            >
              <option value="General Feedback">General feedback</option>
              <option value="Feature Request">Feature request</option>
              <option value="Bug Report">Bug report (no details)</option>
            </select>
          </div>

          <div>
            <label for="user-reports-feedback-message" class="form-label">Your feedback</label>
            <textarea
              id="user-reports-feedback-message"
              v-model="feedbackMessage"
              data-testid="user-reports-feedback-message"
              rows="4"
              :disabled="submitting"
              aria-required="true"
              :aria-invalid="feedbackMessageField.ariaInvalid.value"
              :aria-describedby="feedbackMessageField.describedBy.value"
              placeholder="What should Syncify do better?"
              :class="['form-field', { 'border-error': feedbackMessageField.isInvalid.value }]"
            ></textarea>
          </div>
        </template>

        <!-- Destination note -->
        <p data-testid="user-reports-destination" class="form-hint">
          Reports are saved locally as JSON files in your Syncify reports folder, next to the app logs.
          Nothing is sent to a server.
        </p>

        <!-- Validation / submit error -->
        <p v-if="error" id="user-reports-error" data-testid="user-reports-error" class="flex items-start gap-2 text-sm text-error">
          <AppIcon :name="ICONS.status.error" size="sm" class="mt-0.5 shrink-0" />
          <span class="select-text">{{ error }}</span>
        </p>
      </template>
      </div>
    </div>

    <template #footer>
      <template v-if="savedPath">
        <button type="button" data-testid="user-reports-another" class="btn btn--secondary" @click="resetForm">
          Write another
        </button>
        <button type="button" data-testid="user-reports-done" class="btn btn--primary" @click="close">
          Done
        </button>
      </template>
      <template v-else>
        <button
          type="button"
          data-testid="user-reports-cancel"
          :disabled="submitting"
          class="btn btn--secondary"
          @click="requestClose"
        >
          Cancel
        </button>
        <button
          type="button"
          data-testid="user-reports-submit"
          :disabled="submitting"
          :aria-busy="submitting"
          class="btn btn--primary"
          @click="submit"
        >
          <AppIcon v-if="submitting" :name="ICONS.sync.sync" size="sm" class="animate-spin" />
          {{ submitting ? 'Saving...' : submitLabel }}
        </button>
      </template>
    </template>
  </BaseModal>
</template>

<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import BaseModal from '@/components/ui/BaseModal.vue'
import AppIcon from '@/components/ui/AppIcon.vue'
import { ICONS } from '@/design/icons'
import { toolsApi, type UserReportInput } from '@/api/tools'
import { useToast } from '@/composables/useToast'
import { useLiveAnnouncer } from '@/composables/useLiveAnnouncer'
import { formatActionError } from '@/composables/useActionError'
import { useTablist } from '@/composables/useTablist'
import { useFieldError } from '@/composables/useFieldError'

const props = defineProps<{
  /** Whether the modal is visible. */
  modelValue: boolean
  /** Which form opens first: a bug report (default) or the feedback form. */
  initialMode?: 'bug' | 'feedback'
}>()

const emit = defineEmits<{
  (e: 'update:modelValue', value: boolean): void
  (e: 'saved', filePath: string): void
}>()

const toast = useToast()
const { announcePolite, announceAssertive } = useLiveAnnouncer()


const mode = ref<'bug' | 'feedback'>(props.initialMode === 'feedback' ? 'feedback' : 'bug')

const bugMessage = ref('')
const bugSteps = ref('')
// Opt-in that stays true by default, matching the behaviour the help panel had
// before it was removed: the user sees the checkbox and can uncheck it.
const attachLogs = ref(true)

const feedbackType = ref('General Feedback')
const feedbackMessage = ref('')

const submitting = ref(false)
const error = ref('')
const savedPath = ref('')
const savedKind = ref<'bug_report' | 'feedback'>('bug_report')

const bugMessageField = useFieldError({
  errorId: 'user-reports-error',
  error: () => (mode.value === 'bug' ? error.value : ''),
})
const feedbackMessageField = useFieldError({
  errorId: 'user-reports-error',
  error: () => (mode.value === 'feedback' ? error.value : ''),
})

const submitLabel = computed(() => (mode.value === 'bug' ? 'Submit report' : 'Send feedback'))
const savedTitle = computed(() => (savedKind.value === 'bug_report' ? 'Bug report saved' : 'Feedback saved'))

watch(savedPath, (path) => {
  if (path) {
    announcePolite(`${savedTitle.value}. Written to ${path}`)
  }
})

watch(error, (msg) => {
  if (msg) {
    announceAssertive(msg)
  }
})

/** Reset every field so each submission starts from a clean form. */
function resetForm() {
  bugMessage.value = ''
  bugSteps.value = ''
  attachLogs.value = true
  feedbackType.value = 'General Feedback'
  feedbackMessage.value = ''
  error.value = ''
  savedPath.value = ''
  submitting.value = false
}

function switchMode(next: 'bug' | 'feedback') {
  if (mode.value === next) return
  mode.value = next
  // A confirmation belongs to the submission that produced it; switching forms
  // would otherwise leave a stale "saved" banner with the wrong wording.
  savedPath.value = ''
  error.value = ''
}

const reportTabs = useTablist<'bug' | 'feedback'>({
  tabs: [{ value: 'bug' }, { value: 'feedback' }],
  active: mode,
  onSelect: switchMode,
  idPrefix: 'user-reports',
})

// Focus moves to the selected tab ([data-autofocus]) and back to the opener
// through BaseModal's focus trap.
watch(() => props.modelValue, (open) => {
  if (!open) return
  mode.value = props.initialMode === 'feedback' ? 'feedback' : 'bug'
  resetForm()
}, { immediate: true })

async function submit() {
  if (submitting.value) return
  error.value = ''

  const report: UserReportInput =
    mode.value === 'bug'
      ? {
          kind: 'bug_report',
          message: bugMessage.value.trim(),
          steps_to_reproduce: bugSteps.value.trim(),
          attach_logs: attachLogs.value,
        }
      : {
          kind: 'feedback',
          message: feedbackMessage.value.trim(),
          feedback_type: feedbackType.value,
        }

  // The backend rejects empty free text; validating here avoids a useless write
  // and gives the message inline instead of as a failed command.
  if (!report.message) {
    error.value =
      mode.value === 'bug'
        ? 'Describe the bug before saving the report.'
        : 'Write your feedback before sending it.'
    return
  }

  submitting.value = true
  try {
    const saved = await toolsApi.saveUserReport(report)
    // The path is what proves to the user where the report ended up; the
    // backend owns it (timestamped JSON under the reports folder).
    savedPath.value = saved.filePath
    savedKind.value = mode.value === 'bug' ? 'bug_report' : 'feedback'
    emit('saved', saved.filePath)
    toast.success(mode.value === 'bug' ? 'Bug report saved locally' : 'Feedback saved locally')
  } catch (e) {
    error.value = formatActionError(
      e,
      'Could not save the report. Check the app log directory permissions and try again.',
    )
  } finally {
    submitting.value = false
  }
}

function close() {
  emit('update:modelValue', false)
}

/** Closing is blocked while a write is in flight so a report is never lost. */
function requestClose() {
  if (submitting.value) return
  close()
}
</script>
