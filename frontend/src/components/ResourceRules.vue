<template>
  <div>
    <div v-if="!rules.length" class="text-sm text-base-content/60 mb-3">
      No rules yet. Add one below.
    </div>
    <table v-else class="table table-sm">
      <thead>
        <tr>
          <th>Kind</th>
          <th>Value</th>
          <th>Effect</th>
          <th>Schedule</th>
          <th></th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="r in rules" :key="r.id">
          <td>{{ kindLabel(r.kind) }}</td>
          <td class="font-mono text-xs">{{ ruleValueLabel(r) }}</td>
          <td>
            <span class="badge" :class="r.effect === 'deny' ? 'badge-error' : 'badge-success'">{{
              r.effect
            }}</span>
          </td>
          <td class="text-xs">{{ scheduleLabel(r.schedule_id) }}</td>
          <td class="text-right">
            <button class="btn btn-ghost btn-xs text-error" @click="removeRule(r)">Remove</button>
          </td>
        </tr>
      </tbody>
    </table>

    <div class="border-t border-base-300 mt-4 pt-3 grid grid-cols-1 md:grid-cols-5 gap-2 items-end">
      <div class="form-control">
        <label class="label py-1"><span class="label-text">Kind</span></label>
        <select v-model="newRule.kind" class="select select-bordered select-sm">
          <option v-for="k in KINDS" :key="k.value" :value="k.value">{{ k.label }}</option>
        </select>
      </div>
      <div v-if="newRule.kind !== 'open_access'" class="form-control md:col-span-2">
        <label class="label py-1"><span class="label-text">Value</span></label>
        <select
          v-if="newRule.kind === 'role'"
          v-model="newRule.value"
          class="select select-bordered select-sm"
        >
          <option v-for="t in memberTiers" :key="t.name" :value="t.name">
            {{ tiersStore.label(t.name) }} and above
          </option>
        </select>
        <select
          v-else-if="newRule.kind === 'has_role'"
          v-model="newRule.value"
          class="select select-bordered select-sm"
          data-testid="has-role-value"
        >
          <option value="">— pick a role —</option>
          <option v-for="role in roleNames" :key="role" :value="role">{{ role }}</option>
        </select>
        <select
          v-else-if="newRule.kind === 'user'"
          v-model="newRule.value"
          class="select select-bordered select-sm"
        >
          <option value="">— pick a user —</option>
          <option v-for="u in users" :key="u.id" :value="u.id">
            {{ u.full_name }} (@{{ u.username }})
          </option>
        </select>
        <input
          v-else
          v-model="newRule.value"
          type="text"
          class="input input-bordered input-sm"
          placeholder="card ID"
        />
      </div>
      <div class="form-control">
        <label class="label py-1"><span class="label-text">Effect</span></label>
        <select v-model="newRule.effect" class="select select-bordered select-sm">
          <option value="allow">Allow</option>
          <option value="deny">Deny</option>
        </select>
      </div>
      <div class="form-control">
        <label class="label py-1"><span class="label-text">Schedule</span></label>
        <SchedulePicker v-model="newRule.schedule_id" :schedules="schedules" />
      </div>
      <button
        class="btn btn-primary btn-sm md:col-span-5"
        :disabled="newRule.kind === 'open_access' ? !newRule.schedule_id : !newRule.value.trim()"
        @click="addRule"
      >
        Add rule
      </button>
    </div>
  </div>
</template>

<script setup lang="ts">
// #271: the access rules on any resource. A door and a tool are the same kind
// of thing, so this is the one rule editor: the door page shows it for a door
// and Resource Wiring for every resource, through the same resource routes.
import { computed, onMounted, ref, watch } from 'vue'

import type {
  DoorAccessRule,
  DoorRuleEffect,
  DoorRuleKind,
  RbacRole,
  Schedule,
  User,
} from '@/types'
import { rbacApi, resourcesApi } from '@/utils/api'
import SchedulePicker from './SchedulePicker.vue'
import { useTiersStore } from '@/stores/tiers'

const props = defineProps<{
  resourceId: string
  users: User[]
  schedules: Schedule[]
}>()

// A `role` rule names a tier and admits it and every tier above (#301); the
// choices are the server's tiers, not a list kept here. Only tiers carrying
// member access are offered: "a lapsed tier or above" would admit every lapsed
// member, and "the lowest tier or above" everyone signed in.
const tiersStore = useTiersStore()
const memberTiers = computed(() => tiersStore.tiers.filter((t) => t.member))

const emit = defineEmits<{
  /** A message for the page to show; `ok` false for a failure. */
  notify: [message: string, ok: boolean]
}>()

const KINDS: { value: DoorRuleKind; label: string }[] = [
  { value: 'role', label: 'Role (≥)' },
  { value: 'has_role', label: 'Holds role' },
  { value: 'user', label: 'User' },
  { value: 'card', label: 'Card ID' },
  { value: 'open_access', label: 'Open Access' },
]

const rules = ref<DoorAccessRule[]>([])
const catalog = ref<RbacRole[]>([])
const newRule = ref<{
  kind: DoorRuleKind
  value: string
  effect: DoorRuleEffect
  schedule_id: string | null
}>({
  kind: 'role',
  value: '',
  effect: 'allow',
  schedule_id: null,
})

/** Every role a member can be given, by name: what a has_role rule names. */
const roleNames = computed(() => catalog.value.map((r) => r.name).sort())

function kindLabel(kind: string) {
  return KINDS.find((k) => k.value === kind)?.label ?? kind
}
function scheduleLabel(id: string | null | undefined) {
  if (!id) return 'Always'
  const s = props.schedules.find((x) => x.id === id)
  return s?.name ?? id.slice(0, 8)
}
function userLabel(id: string) {
  const u = props.users.find((x) => x.id === id)
  return u ? `${u.full_name} (@${u.username})` : id.slice(0, 8)
}
function ruleValueLabel(r: DoorAccessRule) {
  if (r.kind === 'open_access') return '— (held open on schedule)'
  if (r.kind === 'user') return userLabel(r.value)
  return r.value
}

async function loadRules() {
  const r = await resourcesApi.listRules(props.resourceId)
  if (r.success && r.data) rules.value = r.data
  else emit('notify', r.error || 'Could not load the rules', false)
}

async function loadCatalog() {
  const r = await rbacApi.config()
  if (r.success && r.data) catalog.value = r.data.roles
}

async function addRule() {
  const isOpenAccess = newRule.value.kind === 'open_access'
  // Open Access carries no value but requires a schedule (the server enforces
  // both); every other kind requires a value.
  if (isOpenAccess ? !newRule.value.schedule_id : !newRule.value.value.trim()) return
  const payload = { ...newRule.value, value: isOpenAccess ? '' : newRule.value.value }
  const r = await resourcesApi.addRule(props.resourceId, payload)
  if (r.success) {
    emit('notify', 'Rule added', true)
    newRule.value.value = newRule.value.kind === 'role' ? (tiersStore.member?.name ?? '') : ''
    newRule.value.schedule_id = null
    await loadRules()
  } else emit('notify', r.error || 'Failed to add rule', false)
}

async function removeRule(rule: DoorAccessRule) {
  if (!confirm('Remove this rule?')) return
  const r = await resourcesApi.removeRule(props.resourceId, rule.id)
  if (r.success) {
    emit('notify', 'Rule removed', true)
    await loadRules()
  } else emit('notify', r.error || 'Failed to remove rule', false)
}

onMounted(() => {
  void loadRules()
  void loadCatalog()
  void tiersStore.load().then(() => {
    if (newRule.value.kind === 'role' && !newRule.value.value) {
      newRule.value.value = tiersStore.member?.name ?? ''
    }
  })
})
watch(
  () => props.resourceId,
  () => void loadRules()
)
</script>
