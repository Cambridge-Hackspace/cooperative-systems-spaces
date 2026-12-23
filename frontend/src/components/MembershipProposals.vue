<template>
  <div class="card bg-base-100 shadow-xl mb-6 membership-proposals">
    <div class="card-body">
      <h2 class="card-title">Proposed role changes</h2>
      <p class="text-base-content/70">
        Role changes the membership system wanted to make on its own and is holding for you. Apply
        makes the change; Dismiss leaves it unmade, and it is not proposed again unless things
        change for that person first.
      </p>

      <div v-if="errorMessage" class="alert alert-error" role="alert">
        <span>{{ errorMessage }}</span>
      </div>
      <div v-if="notice" class="alert alert-success" role="status">
        <span>{{ notice }}</span>
      </div>

      <div class="grid gap-2 sm:grid-cols-2 mt-2">
        <label class="form-control">
          <span class="label-text">When someone's dues are paid, or their plan gives a role</span>
          <select v-model="modes.grant" class="select select-bordered automation-grant">
            <option v-for="m in MODES" :key="m.value" :value="m.value">{{ m.label }}</option>
          </select>
        </label>
        <label class="form-control">
          <span class="label-text">When someone lapses, or their plan takes a role back</span>
          <select v-model="modes.removal" class="select select-bordered automation-removal">
            <option v-for="m in MODES" :key="m.value" :value="m.value">{{ m.label }}</option>
          </select>
        </label>
      </div>
      <div class="card-actions justify-end">
        <button
          class="btn btn-sm btn-secondary save-automation"
          :disabled="busy || !modesChanged"
          @click="saveModes"
        >
          Save
        </button>
      </div>

      <p v-if="!proposals.length" class="text-base-content/70 no-proposals">Nothing is waiting.</p>
      <div v-else class="overflow-x-auto">
        <table class="table table-sm proposals">
          <thead>
            <tr>
              <th>Person</th>
              <th>Change</th>
              <th>Why</th>
              <th>Since</th>
              <th><span class="sr-only">Actions</span></th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="p in proposals" :key="p.id" class="proposal">
              <td>
                <div class="font-medium">{{ p.user_name }}</div>
                <div class="text-xs text-base-content/60">{{ p.user_email }}</div>
              </td>
              <td class="proposal-change">{{ describe(p) }}</td>
              <td>{{ p.reason }}</td>
              <td class="whitespace-nowrap">{{ since(p.first_seen_at) }}</td>
              <td class="whitespace-nowrap">
                <button
                  class="btn btn-xs btn-primary apply-proposal"
                  :disabled="busy"
                  @click="act(p, 'apply')"
                >
                  Apply
                </button>
                <button
                  class="btn btn-xs btn-ghost ml-1 dismiss-proposal"
                  :disabled="busy"
                  @click="act(p, 'dismiss')"
                >
                  Dismiss
                </button>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, reactive, ref } from 'vue'
import {
  membershipAdminApi,
  type AutomationMode,
  type MembershipAutomation,
  type RoleProposal,
} from '@/utils/api'

const MODES: { value: AutomationMode; label: string }[] = [
  { value: 'automatic', label: 'Make the change' },
  { value: 'shadow', label: 'Propose it here' },
  { value: 'off', label: 'Do nothing' },
]

const proposals = ref<RoleProposal[]>([])
const saved = ref<MembershipAutomation | null>(null)
const modes = reactive<MembershipAutomation>({ grant: 'automatic', removal: 'automatic' })
const busy = ref(false)
const errorMessage = ref<string | null>(null)
const notice = ref<string | null>(null)

const emit = defineEmits<{ (e: 'changed'): void }>()

const modesChanged = computed(
  () =>
    saved.value !== null &&
    (saved.value.grant !== modes.grant || saved.value.removal !== modes.removal)
)

/** The change in words: what the person has now and what they would have. */
function describe(p: RoleProposal): string {
  if (p.change === 'tier') {
    return `Tier ${p.from_role ?? '?'} → ${p.to_role ?? '?'}`
  }
  return p.kind === 'grant' ? `Give ${p.to_role ?? '?'}` : `Take back ${p.from_role ?? '?'}`
}

function since(at: string): string {
  return new Date(at).toLocaleDateString()
}

async function load() {
  const [list, auto] = await Promise.all([
    membershipAdminApi.listProposals('open'),
    membershipAdminApi.automation(),
  ])
  if (list.success && list.data) {
    proposals.value = list.data
  } else {
    errorMessage.value = list.error || 'Failed to load proposed role changes'
  }
  if (auto.success && auto.data) {
    saved.value = { ...auto.data }
    modes.grant = auto.data.grant
    modes.removal = auto.data.removal
  } else {
    errorMessage.value = auto.error || 'Failed to load the automation settings'
  }
}

async function saveModes() {
  busy.value = true
  errorMessage.value = null
  notice.value = null
  const res = await membershipAdminApi.setAutomation({ grant: modes.grant, removal: modes.removal })
  busy.value = false
  if (res.success && res.data) {
    saved.value = { ...res.data }
    notice.value = 'Saved. It applies from the next change the system makes.'
  } else {
    errorMessage.value = res.error || 'Failed to save'
  }
}

async function act(p: RoleProposal, action: 'apply' | 'dismiss') {
  busy.value = true
  errorMessage.value = null
  notice.value = null
  const res =
    action === 'apply'
      ? await membershipAdminApi.applyProposal(p.id)
      : await membershipAdminApi.dismissProposal(p.id)
  if (res.success) {
    notice.value = `${action === 'apply' ? 'Applied' : 'Dismissed'}: ${describe(p)} for ${p.user_name}.`
    emit('changed')
  } else {
    errorMessage.value = res.error || `Failed to ${action}`
  }
  // Reloaded either way: a proposal that no longer fits is closed by the
  // server, and should leave the list.
  await load()
  busy.value = false
}

onMounted(load)
</script>
