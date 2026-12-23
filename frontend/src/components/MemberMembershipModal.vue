<template>
  <dialog class="modal modal-open" role="dialog" aria-labelledby="member-membership-title">
    <div class="modal-box max-w-xl">
      <h3 id="member-membership-title" class="font-bold text-lg">
        Membership of <span class="font-mono">{{ username }}</span>
      </h3>

      <div v-if="errorMessage" class="alert alert-error mt-4" role="alert">
        <span>{{ errorMessage }}</span>
      </div>

      <div v-if="loading" class="flex justify-center py-6">
        <span class="loading loading-spinner"></span>
      </div>

      <template v-else-if="dues">
        <dl class="grid grid-cols-2 gap-x-4 gap-y-1 mt-4 text-sm">
          <dt class="text-base-content/60">Standing</dt>
          <dd class="member-standing">{{ dues.enrolled ? 'Enrolled' : 'Not enrolled' }}</dd>
          <dt class="text-base-content/60">Owes per period</dt>
          <dd class="member-owes">
            <span v-if="dues.exempt">Nothing (exempt)</span>
            <span v-else>{{ dues.due_amount }}</span>
            <span v-if="!dues.exempt && dues.due_amount !== dues.plan_due_amount">
              (plan: {{ dues.plan_due_amount }})
            </span>
          </dd>
          <dt class="text-base-content/60">Next due</dt>
          <dd class="member-next-due">{{ dues.next_due_at ? fmt(dues.next_due_at) : '—' }}</dd>
          <dt class="text-base-content/60">Balance</dt>
          <dd class="member-balance">{{ dues.balance }}</dd>
        </dl>

        <h4 class="font-medium mt-5">Plan</h4>
        <div class="flex gap-2 items-center">
          <select v-model="planChoice" class="select select-bordered select-sm member-plan">
            <option v-for="p in choosablePlans" :key="p.id" :value="p.id">
              {{ p.name }} ({{ p.due_amount }}){{ p.archived ? ' — archived' : '' }}
            </option>
          </select>
          <button
            class="btn btn-sm save-member-plan"
            :disabled="busy || planChoice === dues.plan_id"
            @click="savePlan"
          >
            Move
          </button>
        </div>
        <p class="text-xs text-base-content/60 mt-1">
          Nothing is charged now and the renewal date does not move. An enrolled member's tier
          follows the plan at once.
        </p>

        <h4 class="font-medium mt-5">Dues override</h4>
        <div v-if="dues.in_force" class="text-sm member-override" data-testid="override-in-force">
          <span v-if="dues.in_force.kind === 'exempt'">Exempt from dues.</span>
          <span v-else>Pays {{ dues.in_force.amount }} per period.</span>
          <span> Reason: {{ dues.in_force.reason }}.</span>
          <span v-if="dues.in_force.ends_at"> Ends {{ fmt(dues.in_force.ends_at) }}.</span>
          <button
            class="btn btn-xs btn-outline btn-error ml-2 clear-override"
            :disabled="busy"
            @click="clearOverride"
          >
            Remove
          </button>
        </div>
        <p v-else class="text-sm text-base-content/60 member-no-override">
          None: they owe their plan's dues.
        </p>

        <div class="grid grid-cols-1 sm:grid-cols-2 gap-2 mt-3">
          <select v-model="kind" class="select select-bordered select-sm override-kind">
            <option value="amount">Another amount</option>
            <option value="exempt">Exempt</option>
          </select>
          <input
            v-if="kind === 'amount'"
            v-model="amount"
            type="text"
            inputmode="decimal"
            class="input input-bordered input-sm override-amount"
            placeholder="Amount per period, e.g. 10.00"
          />
          <input
            v-model="reason"
            type="text"
            class="input input-bordered input-sm override-reason sm:col-span-2"
            placeholder="Reason (required): why this member pays differently"
          />
          <label class="form-control sm:col-span-2">
            <span class="label-text text-xs">Ends on (optional)</span>
            <input
              v-model="endsOn"
              type="date"
              class="input input-bordered input-sm override-ends"
            />
          </label>
        </div>
        <button
          class="btn btn-sm btn-primary mt-2 save-override"
          :disabled="busy || !canSaveOverride"
          @click="saveOverride"
        >
          {{ dues.in_force ? 'Replace override' : 'Set override' }}
        </button>

        <template v-if="pastOverrides.length">
          <h4 class="font-medium mt-5">Earlier overrides</h4>
          <ul class="text-xs divide-y divide-base-200" data-testid="override-history">
            <li v-for="o in pastOverrides" :key="o.id" class="py-1">
              {{ o.kind === 'exempt' ? 'Exempt' : o.amount }} — {{ o.reason }} — set
              {{ fmt(o.created_at) }}{{ o.revoked_at ? `, removed ${fmt(o.revoked_at)}` : '' }}
            </li>
          </ul>
        </template>

        <template v-if="onboarding">
          <h4 class="font-medium mt-5">Onboarding</h4>
          <p class="text-xs member-onboarding" :data-state="onboarding.state">
            {{ onboardingText }}
          </p>
        </template>

        <template v-if="signatures.length">
          <h4 class="font-medium mt-5">Signed documents</h4>
          <ul class="text-xs divide-y divide-base-200" data-testid="member-signatures">
            <li v-for="s in signatures" :key="s.id" class="py-1">
              <router-link :to="`/signatures/${s.id}`" class="link">{{ s.title }}</router-link>
              — version {{ s.version }}, {{ s.method }}, {{ fmt(s.signed_at) }}
            </li>
          </ul>
        </template>

        <template v-if="auto">
          <h4 class="font-medium mt-5">Role changes</h4>
          <p class="text-xs text-base-content/60 member-arrival">
            {{ arrivalText }} What applies now: dues paid — {{ modeText(auto.effective.grant) }};
            lapsed — {{ modeText(auto.effective.removal) }}.
          </p>
          <div class="grid gap-2 sm:grid-cols-2 mt-1">
            <label class="form-control">
              <span class="label-text text-xs">When their dues are paid</span>
              <select v-model="personGrant" class="select select-bordered select-sm person-grant">
                <option v-for="m in PERSON_MODES" :key="m.value" :value="m.value">
                  {{ m.label }}
                </option>
              </select>
            </label>
            <label class="form-control">
              <span class="label-text text-xs">When they lapse</span>
              <select
                v-model="personRemoval"
                class="select select-bordered select-sm person-removal"
              >
                <option v-for="m in PERSON_MODES" :key="m.value" :value="m.value">
                  {{ m.label }}
                </option>
              </select>
            </label>
          </div>
          <button
            class="btn btn-sm mt-2 save-person-automation"
            :disabled="busy || (personGrant === auto.grant && personRemoval === auto.removal)"
            @click="savePersonAutomation"
          >
            Save
          </button>
        </template>
      </template>

      <div class="modal-action">
        <button class="btn close-member-membership" @click="$emit('close')">Close</button>
      </div>
    </div>
  </dialog>
</template>

<script setup lang="ts">
// One member's membership, for an admin (#274): the plan they are on, what
// they actually owe, and the override that makes it differ from the plan.
//
// An override is a decision about one person, so it cannot be saved without a
// reason; the server refuses it too.
import { computed, onMounted, ref } from 'vue'
import type { SignatureSummary, SpaceCourseOverview } from '@/types'
import {
  memberDocumentsApi,
  membershipAdminApi,
  trainingApi,
  type MemberDues,
  type MembershipPlan,
  type PersonAutomation,
  type ScopeMode,
  type SetDuesOverride,
} from '@/utils/api'

const props = defineProps<{ userId: string; username: string }>()
const emit = defineEmits<{ (e: 'close'): void; (e: 'changed'): void }>()

const dues = ref<MemberDues | null>(null)
const plans = ref<MembershipPlan[]>([])
const planChoice = ref('')
const loading = ref(true)
// #295: their progress on the space's own course. Null when it could not be
// read (a caller without training.certify), so the section is left out rather
// than shown wrong.
const onboarding = ref<SpaceCourseOverview | null>(null)
// #296: what they have signed; empty when none, or it cannot be read.
const signatures = ref<SignatureSummary[]>([])
const busy = ref(false)
const errorMessage = ref<string | null>(null)

const kind = ref<'amount' | 'exempt'>('amount')
const amount = ref('')
const reason = ref('')
const endsOn = ref('')

// Cutover todo 5: this person's own rules for the role changes the
// membership system makes on its own. They beat the rules for everyone and
// for how the person arrived.
const PERSON_MODES: { value: ScopeMode; label: string }[] = [
  { value: 'inherit', label: 'As for others like them' },
  { value: 'automatic', label: 'Make the change' },
  { value: 'shadow', label: 'Propose it' },
  { value: 'off', label: 'Do nothing' },
]
const auto = ref<PersonAutomation | null>(null)
const personGrant = ref<ScopeMode>('inherit')
const personRemoval = ref<ScopeMode>('inherit')

const arrivalText = computed(() => {
  switch (auto.value?.arrival) {
    case 'checkout':
      return 'Signed up through this site.'
    case 'import':
      return 'Brought over from Stripe by the import.'
    default:
      return 'No Stripe link.'
  }
})

function modeText(m: string): string {
  return { automatic: 'make the change', shadow: 'propose it', off: 'do nothing' }[m] ?? m
}

function showAutomation(a: PersonAutomation) {
  auto.value = a
  personGrant.value = a.grant
  personRemoval.value = a.removal
}

async function savePersonAutomation() {
  busy.value = true
  errorMessage.value = null
  const res = await membershipAdminApi.setPersonAutomation(props.userId, {
    grant: personGrant.value,
    removal: personRemoval.value,
  })
  if (res.success && res.data) {
    showAutomation(res.data)
    emit('changed')
  } else {
    errorMessage.value = res.error || 'Could not save their role-change rules'
  }
  busy.value = false
}

/** Plans this member can be moved to: live ones, and the one they are on. */
const choosablePlans = computed(() =>
  plans.value.filter((p) => !p.archived || p.id === dues.value?.plan_id)
)
const pastOverrides = computed(() =>
  (dues.value?.history ?? []).filter((o) => o.id !== dues.value?.in_force?.id)
)
const canSaveOverride = computed(
  () => reason.value.trim().length > 0 && (kind.value === 'exempt' || amount.value.trim() !== '')
)

function fmt(iso: string): string {
  const d = new Date(iso)
  return isNaN(d.getTime()) ? iso : d.toLocaleDateString()
}

function show(view: MemberDues) {
  dues.value = view
  planChoice.value = view.plan_id
}

const onboardingText = computed(() => {
  const o = onboarding.value
  if (!o) return ''
  if (o.state === 'no_course') return 'The space has no onboarding course yet.'
  const done = o.steps.filter((s) => s.user_progress?.status === 'completed').length
  if (o.state === 'complete') return `Complete: all ${o.steps.length} step(s) done.`
  return `Not complete: ${done} of ${o.steps.length} step(s) done, or a step has expired.`
})

async function load() {
  loading.value = true
  errorMessage.value = null
  const [mine, all, rules, course, signed] = await Promise.all([
    membershipAdminApi.memberDues(props.userId),
    membershipAdminApi.listPlans(),
    membershipAdminApi.personAutomation(props.userId),
    trainingApi.getSpaceCourseOverview(props.userId),
    memberDocumentsApi.ofMember(props.userId),
  ])
  signatures.value = signed.success && signed.data ? signed.data : []
  onboarding.value = course.success && course.data ? course.data : null
  if (mine.success && mine.data) show(mine.data)
  else errorMessage.value = mine.error || 'Could not load this member'
  if (all.success && all.data) plans.value = all.data
  if (rules.success && rules.data) showAutomation(rules.data)
  loading.value = false
}

async function savePlan() {
  busy.value = true
  errorMessage.value = null
  const res = await membershipAdminApi.setMemberPlan(props.userId, planChoice.value)
  if (!res.success) {
    errorMessage.value = res.error || 'Could not move the member'
  } else {
    emit('changed')
  }
  busy.value = false
  await load()
}

async function saveOverride() {
  busy.value = true
  errorMessage.value = null
  const body: SetDuesOverride = { kind: kind.value, reason: reason.value.trim() }
  if (kind.value === 'amount') body.amount = amount.value.trim()
  // The end of the chosen day, in the admin's own zone.
  if (endsOn.value) body.ends_at = new Date(`${endsOn.value}T23:59:59`).toISOString()
  const res = await membershipAdminApi.setMemberOverride(props.userId, body)
  if (res.success && res.data) {
    show(res.data)
    amount.value = ''
    reason.value = ''
    endsOn.value = ''
    emit('changed')
  } else {
    errorMessage.value = res.error || 'Could not set the override'
  }
  busy.value = false
}

async function clearOverride() {
  busy.value = true
  errorMessage.value = null
  const res = await membershipAdminApi.clearMemberOverride(props.userId)
  if (res.success && res.data) {
    show(res.data)
    emit('changed')
  } else {
    errorMessage.value = res.error || 'Could not remove the override'
  }
  busy.value = false
}

onMounted(load)
</script>
