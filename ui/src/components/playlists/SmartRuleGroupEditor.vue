<template>
  <div class="smart-rule-group rounded-xl border border-gray-200 dark:border-border-dark p-3" data-testid="smart-rule-group">
    <div class="flex flex-wrap items-center gap-2 mb-3">
      <span class="text-xs font-medium text-gray-500">Match</span>
      <select
        :value="modelValue.match"
        class="px-2 py-1 bg-gray-100 dark:bg-surface-highlight rounded-lg text-sm text-gray-900 dark:text-white"
        data-testid="smart-group-match"
        @change="onMatchChange"
      >
        <option value="all">all</option>
        <option value="any">any</option>
      </select>
      <span class="text-xs text-gray-500">of these {{ nodes.length === 1 ? 'condition' : 'conditions' }}</span>
      <button
        v-if="removable"
        type="button"
        class="ml-auto p-1 text-red-500 hover:bg-red-50 dark:hover:bg-red-500/10 rounded"
        aria-label="Remove group"
        data-testid="smart-remove-group"
        @click="emit('remove')"
      >
        <span class="material-symbols-outlined text-lg">delete</span>
      </button>
    </div>

    <p v-if="!nodes.length" class="text-xs text-gray-500 mb-3">This group has no conditions yet.</p>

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
            class="px-2 py-2 bg-gray-100 dark:bg-surface-highlight rounded-lg text-sm text-gray-900 dark:text-white"
            data-testid="smart-rule-field"
            @change="onFieldChange(node.index, $event)"
          >
            <option v-for="option in SMART_FIELD_OPTIONS" :key="option.value" :value="option.value">
              {{ option.label }}
            </option>
          </select>

          <select
            :value="node.rule.operator"
            class="px-2 py-2 bg-gray-100 dark:bg-surface-highlight rounded-lg text-sm text-gray-900 dark:text-white"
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
            class="px-2 py-2 bg-gray-100 dark:bg-surface-highlight rounded-lg text-sm text-gray-900 dark:text-white"
            data-testid="smart-rule-value"
            @change="onValueChange(node.index, $event)"
          >
            <option value="true">true</option>
            <option value="false">false</option>
          </select>

          <input
            v-else
            :value="node.rule.value"
            :type="inputType(node.rule.field)"
            :step="smartFieldOption(node.rule.field).input === 'number' ? '1' : undefined"
            class="flex-1 min-w-32 px-3 py-2 bg-gray-100 dark:bg-surface-highlight rounded-lg text-sm text-gray-900 dark:text-white"
            data-testid="smart-rule-value"
            @input="onValueChange(node.index, $event)"
          >

          <button
            type="button"
            class="p-1 text-red-500 hover:bg-red-50 dark:hover:bg-red-500/10 rounded"
            aria-label="Remove condition"
            data-testid="smart-remove-rule"
            @click="removeNode(node.index)"
          >
            <span class="material-symbols-outlined text-lg">close</span>
          </button>
        </div>
      </template>
    </div>

    <div class="flex flex-wrap gap-2 mt-3">
      <button
        type="button"
        class="text-sm text-primary hover:underline flex items-center gap-1"
        data-testid="smart-add-rule"
        @click="addRule"
      >
        <span class="material-symbols-outlined text-sm">add</span>
        Add condition
      </button>
      <button
        type="button"
        class="text-sm text-gray-500 hover:text-primary flex items-center gap-1"
        data-testid="smart-add-group"
        @click="addGroup"
      >
        <span class="material-symbols-outlined text-sm">account_tree</span>
        Add group
      </button>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed } from 'vue'
import type {
  SmartPlaylistRule,
  SmartPlaylistRuleGroup,
  SmartPlaylistRuleNode,
} from '@/api/types'
import {
  SMART_FIELD_OPTIONS,
  SMART_OPERATOR_LABELS,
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
