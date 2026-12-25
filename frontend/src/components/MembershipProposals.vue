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

      <div class="overflow-x-auto mt-2">
        <table class="table table-sm automation">
          <thead>
            <tr>
              <th>Who</th>
              <th>When dues are paid, or their plan gives a role</th>
              <th>When they lapse, or their plan takes a role back</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="g in GROUPS" :key="g.scope" :class="`automation-${g.scope}`">
              <td>
                <div class="font-medium">{{ g.label }}</div>
                <div class="text-xs text-base-content/60">{{ g.hint }}</div>
              </td>
              <td v-for="kind in KINDS" :key="kind">
                <select
                  v-model="draft[g.scope][kind]"
                  :class="`select select-bordered select-sm automation-${kind}`"
                  :aria-label="`${g.label}: ${kind === 'grant' ? 'when dues are paid' : 'when they lapse'}`"
                >
                  <option v-if="g.scope !== 'everyone'" value="inherit">Same as everyone</option>
                  <option v-for="m in MODES" :key="m.value" :value="m.value">{{ m.label }}</option>
                </select>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
      <div v-if="people.length" class="text-sm automation-people">
        <p class="text-base-content/70">
          Set for one person, which beats the rows above. Change it from that member’s membership.
        </p>
        <ul class="list-disc ml-5">
          <li v-for="p in people" :key="p.user_id" class="automation-person">
            {{ p.full_name || p.email }}: {{ personSummary(p) }}
          </li>
        </ul>
      </div>
      <div class="card-actions justify-end">
        <button
          class="btn btn-sm btn-secondary save-automation"
          :disabled="busy || !changedScopes.length"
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
  type AutomationScope,
  type MembershipAutomation,
  type PersonModes,
  type RoleProposal,
  type ScopeModes,
} from '@/utils/api'

const MODES: { value: AutomationMode; label: string }[] = [
  { value: 'automatic', label: 'Make the change' },
  { value: 'shadow', label: 'Propose it here' },
  { value: 'off', label: 'Do nothing' },
]
const KINDS = ['grant', 'removal'] as const
const GROUPS: { scope: AutomationScope; label: string; hint: string }[] = [
  { scope: 'everyone', label: 'Everyone', hint: 'Unless a row below or a person says otherwise' },
  { scope: 'checkout', label: 'Signed up here', hint: 'Joined through this site’s checkout' },
  {
    scope: 'import',
    label: 'Brought over from Stripe',
    hint: 'Existing subscribers linked by the import',
  },
]

const proposals = ref<RoleProposal[]>([])
const saved = ref<Record<AutomationScope, ScopeModes> | null>(null)
const draft = reactive<Record<AutomationScope, ScopeModes>>({
  everyone: { grant: 'automatic', removal: 'automatic' },
  checkout: { grant: 'inherit', removal: 'inherit' },
  import: { grant: 'inherit', removal: 'inherit' },
})
const people = ref<PersonModes[]>([])
const busy = ref(false)
const errorMessage = ref<string | null>(null)
const notice = ref<string | null>(null)

const emit = defineEmits<{ (e: 'changed'): void }>()

const changedScopes = computed(() => {
  // Read once, so the null check still holds inside the filter's closure.
  const was = saved.value
  if (was === null) return []
  return GROUPS.map((g) => g.scope).filter(
    (s) => was[s].grant !== draft[s].grant || was[s].removal !== draft[s].removal
  )
})

function modeLabel(m: string): string {
  return MODES.find((x) => x.value === m)?.label ?? 'as their group'
}

function personSummary(p: PersonModes): string {
  return `paid: ${modeLabel(p.grant).toLowerCase()}, lapsed: ${modeLabel(p.removal).toLowerCase()}`
}

function take(a: MembershipAutomation) {
  saved.value = {
    everyone: { ...a.everyone },
    checkout: { ...a.checkout },
    import: { ...a.import },
  }
  for (const g of GROUPS) {
    draft[g.scope] = { ...a[g.scope] }
  }
  people.value = a.people
}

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
    take(auto.data)
  } else {
    errorMessage.value = auto.error || 'Failed to load the automation settings'
  }
}

async function saveModes() {
  busy.value = true
  errorMessage.value = null
  notice.value = null
  for (const scope of changedScopes.value) {
    const res = await membershipAdminApi.setAutomation({ scope, ...draft[scope] })
    if (!res.success || !res.data) {
      errorMessage.value = res.error || 'Failed to save'
      busy.value = false
      return
    }
    take(res.data)
  }
  busy.value = false
  notice.value = 'Saved. It applies from the next change the system makes.'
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
