<template>
  <div class="smart-rule-group rounded-xl border border-line bg-surface p-3" data-testid="smart-rule-group">
    <div class="flex flex-wrap items-center gap-2 mb-3">
      <span class="text-xs font-medium text-ink-2">Match</span>
      <select
        :value="modelValue.match"
        aria-label="Match condition mode"
        class="filter-field target-min"
        data-testid="smart-group-match"
        @change="onMatchChange"
      >
        <option value="all">All</option>
        <option value="any">Any</option>
      </select>
      <span class="text-xs text-ink-2">of these {{ nodes.length === 1 ? 'condition' : 'conditions' }}</span>
      <button
        v-if="removable"
        type="button"
        class="btn btn--ghost btn--compact target-min ml-auto p-1 text-error"
        aria-label="Remove group"
        data-testid="smart-remove-group"
        @click="emit('remove')"
      >
        <AppIcon :name="ICONS.action.delete" size="md" />
      </button>
    </div>

    <p v-if="!nodes.length" class="text-xs text-ink-2 mb-3">This group has no conditions yet.</p>

    <div class="space-y-2">
      <template v-for="node in nodes" :key="node.key">
        <SmartRuleGroupEditor
          v-if="node.kind === 'group'"
          :model-value="node.group"
          :depth="depth + 1"
          @update:model-value="updateNode(node.index, $event)"
          @remove="removeNode(node.index)"
        />

        <div
          v-else
          class="smart-rule-row flex flex-wrap items-center gap-2"
          data-testid="smart-rule-row"
        >
          <select
            :value="node.rule.field"
            aria-label="Rule field"
            class="filter-field target-min"
            data-testid="smart-rule-field"
            @change="onFieldChange(node.index, $event)"
          >
            <option v-for="option in SMART_FIELD_OPTIONS" :key="option.value" :value="option.value">
              {{ option.label }}
            </option>
          </select>

          <select
            :value="node.rule.operator"
            aria-label="Rule operator"
            class="filter-field target-min"
            data-testid="smart-rule-operator"
            @change="onOperatorChange(node.index, $event)"
          >
            <option
              v-for="operator in smartFieldOption(node.rule.field).operators"
              :key="operator"
              :value="operator"
            >
              {{ SMART_OPERATOR_LABELS[operator] }}
            </option>
          </select>

          <select
            v-if="smartFieldOption(node.rule.field).input === 'boolean'"
            :value="node.rule.value === 'true' ? 'true' : 'false'"
            :aria-label="`Rule value for ${smartFieldOption(node.rule.field).label}`"
            class="filter-field target-min"
            data-testid="smart-rule-value"
            @change="onValueChange(node.index, $event)"
          >
            <option value="true">Yes</option>
            <option value="false">No</option>
          </select>

          <select
            v-else-if="smartFieldOption(node.rule.field).choices"
            :value="choicesFor(node.rule).find(c => c.value.toLowerCase() === node.rule.value.trim().toLowerCase())?.value ?? ''"
            :aria-label="`Rule value for ${smartFieldOption(node.rule.field).label}`"
            class="filter-field flex-1 min-w-32 target-min"
            data-testid="smart-rule-value"
            @change="onValueChange(node.index, $event)"
          >
            <option value="" disabled>Choose…</option>
            <option v-for="choice in choicesFor(node.rule)" :key="choice.value" :value="choice.value">
              {{ choice.label }}
            </option>
          </select>

          <input
            v-else
            :value="node.rule.value"
            :type="inputType(node.rule.field)"
            :aria-label="`Rule value for ${smartFieldOption(node.rule.field).label}`"
            :step="smartFieldOption(node.rule.field).input === 'number' ? '1' : undefined"
            class="form-field flex-1 min-w-32 target-min"
            data-testid="smart-rule-value"
            @input="onValueChange(node.index, $event)"
          >

          <IconButton
            class="btn btn--ghost btn--compact target-min p-1 text-error"
            :label="formatActionLabel('Remove condition', smartFieldOption(node.rule.field).label)"
            :icon="ICONS.nav.close"
            icon-size="md"
            data-testid="smart-remove-rule"
            @click="removeNode(node.index)"
          />
          <span v-if="!isCompleteSmartRule(node.rule)" class="text-xs text-warn" data-testid="smart-rule-incomplete">
            No value yet, so this condition is ignored.
          </span>
        </div>
      </template>
    </div>

    <div class="flex flex-wrap gap-2 mt-3">
      <button
        type="button"
        class="btn btn--ghost btn--compact target-min text-sm text-accent-ink flex items-center gap-1"
        data-testid="smart-add-rule"
        @click="addRule"
      >
        <AppIcon :name="ICONS.action.add" size="sm" />
        Add condition
      </button>
      <button
        v-if="depth < SMART_PLAYLIST_MAX_GROUP_DEPTH"
        type="button"
        class="btn btn--ghost btn--compact target-min text-sm text-ink-2 hover:text-accent-ink flex items-center gap-1"
        data-testid="smart-add-group"
        @click="addGroup"
      >
        <AppIcon :name="ICONS.sync.sourceTree" size="sm" />
        Add group
      </button>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed } from 'vue'
import { AppIcon } from '@/components/ui'
import IconButton from '@/components/IconButton.vue'
import { ICONS } from '@/design/icons'
import { formatActionLabel } from '@/utils/actionLabel'
import type {
  SmartPlaylistRule,
  SmartPlaylistRuleGroup,
  SmartPlaylistRuleNode,
} from '@/api/types'
import {
  SMART_FIELD_OPTIONS,
  SMART_OPERATOR_LABELS,
  SMART_PLAYLIST_MAX_GROUP_DEPTH,
  isCompleteSmartRule,
  createSmartGroup,
  createSmartRule,
  defaultSmartOperator,
  smartFieldOption,
} from '@/utils/smartPlaylistRules'

type EditableNode =
  | { kind: 'group'; index: number; key: string; group: SmartPlaylistRuleGroup }
  | { kind: 'rule'; index: number; key: string; rule: SmartPlaylistRule }

const props = withDefaults(
  defineProps<{
    modelValue: SmartPlaylistRuleGroup
    depth?: number
    removable?: boolean
  }>(),
  { depth: 0, removable: true },
)

const emit = defineEmits<{
  (event: 'update:modelValue', value: SmartPlaylistRuleGroup): void
  (event: 'remove'): void
}>()

const nodes = computed<EditableNode[]>(() =>
  props.modelValue.rules.map((node, index) => {
    if ('rules' in node) {
      return { kind: 'group', index, key: `g${index}`, group: node }
    }
    return { kind: 'rule', index, key: `r${index}`, rule: node }
  }),
)

/** Un valor guardado fuera de la lista se sigue viendo: no se cambia solo. */
function choicesFor(rule: SmartPlaylistRule) {
  const choices = smartFieldOption(rule.field).choices ?? []
  const known = choices.some(choice => choice.value === rule.value.trim().toLowerCase())
  return !rule.value || known ? choices : [...choices, { value: rule.value, label: rule.value }]
}

function replaceNode(index: number, node: SmartPlaylistRuleNode) {
  const rules = [...props.modelValue.rules]
  rules[index] = node
  emit('update:modelValue', { ...props.modelValue, rules })
}

function updateNode(index: number, node: SmartPlaylistRuleGroup) {
  replaceNode(index, node)
}

function removeNode(index: number) {
  const rules = props.modelValue.rules.filter((_, current) => current !== index)
  emit('update:modelValue', { ...props.modelValue, rules })
}

function addRule() {
  emit('update:modelValue', {
    ...props.modelValue,
    rules: [...props.modelValue.rules, createSmartRule()],
  })
}

function addGroup() {
  emit('update:modelValue', {
    ...props.modelValue,
    rules: [...props.modelValue.rules, createSmartGroup()],
  })
}

function onMatchChange(event: Event) {
  const match = (event.target as HTMLSelectElement).value === 'any' ? 'any' : 'all'
  emit('update:modelValue', { ...props.modelValue, match })
}

function inputType(field: SmartPlaylistRule['field']): 'text' | 'number' | 'date' {
  const input = smartFieldOption(field).input
  if (input === 'number') return 'number'
  if (input === 'date' || input === 'datetime') return 'date'
  return 'text'
}

function onFieldChange(index: number, event: Event) {
  const field = (event.target as HTMLSelectElement).value as SmartPlaylistRule['field']
  replaceNode(index, {
    field,
    operator: defaultSmartOperator(field),
    value: smartFieldOption(field).input === 'boolean' ? 'true' : '',
  })
}

function onOperatorChange(index: number, event: Event) {
  const current = props.modelValue.rules[index]
  if (!current || 'rules' in current) return
  replaceNode(index, {
    ...current,
    operator: (event.target as HTMLSelectElement).value as SmartPlaylistRule['operator'],
  })
}

function onValueChange(index: number, event: Event) {
  const current = props.modelValue.rules[index]
  if (!current || 'rules' in current) return
  replaceNode(index, {
    ...current,
    value: (event.target as HTMLInputElement | HTMLSelectElement).value,
  })
}
</script>
