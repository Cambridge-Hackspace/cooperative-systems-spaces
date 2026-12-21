<template>
  <div class="card bg-base-100 shadow-xl">
    <div class="card-body">
      <h2 class="card-title text-2xl mb-4">
        <svg class="w-6 h-6" fill="none" stroke="currentColor" viewBox="0 0 24 24">
          <path
            stroke-linecap="round"
            stroke-linejoin="round"
            stroke-width="2"
            d="M3 10h18M7 15h1m4 0h1m-7 4h12a3 3 0 003-3V8a3 3 0 00-3-3H6a3 3 0 00-3 3v8a3 3 0 003 3z"
          />
        </svg>
        {{ planName }}
      </h2>

      <div v-if="errorMessage" class="alert alert-error mb-4" role="alert">
        <span>{{ errorMessage }}</span>
      </div>

      <div v-if="loading" class="text-base-content/70">Loading membership…</div>

      <template v-else>
        <div class="mb-4 space-y-1">
          <p>
            <span class="font-semibold">Status:</span>
            <span
              class="badge ml-2 membership-status"
              :class="isMember ? 'badge-success' : 'badge-ghost'"
            >
              {{ isMember ? 'Member' : 'Not a current member' }}
            </span>
          </p>
          <p>
            <span class="font-semibold">Balance:</span>
            <span class="ml-2 membership-balance">{{ currency }} {{ balance }}</span>
          </p>
          <p>
            <span class="font-semibold">Dues:</span>
            <span v-if="duesExempt" class="ml-2 membership-dues">Exempt from dues</span>
            <span v-else class="ml-2 membership-dues">
              {{ currency }} {{ dueAmount }} {{ periodLabel(duePeriod) }}
            </span>
          </p>
          <p v-if="nextDueAt">
            <span class="font-semibold">Next dues due:</span>
            <span class="ml-2">{{ formatDate(nextDueAt) }}</span>
          </p>
        </div>

        <!-- #275. Offered only where there is a choice to make: with one plan
             on offer the card reads as it always has. -->
        <fieldset
          v-if="stripeEnabled && showChooser"
          class="mb-4 membership-plan-chooser"
          data-testid="plan-chooser"
        >
          <legend class="font-semibold mb-1">Choose a plan</legend>
          <label
            v-for="p in choices"
            :key="p.id"
            class="label cursor-pointer justify-start gap-3"
            :data-plan-choice="p.id"
          >
            <input
              v-model="chosenPlan"
              type="radio"
              name="membership-plan"
              class="radio"
              :value="p.id"
            />
            <span>
              <span class="font-medium">{{ p.name }}</span>
              <span class="text-base-content/70">
                — {{ currency }} {{ p.due_amount }} {{ periodLabel(p.due_period) }}
              </span>
              <span v-if="p.mine" class="badge badge-sm badge-neutral ml-1">your plan</span>
              <span v-if="p.description" class="block text-sm text-base-content/60">
                {{ p.description }}
              </span>
            </span>
          </label>
        </fieldset>
        <p
          v-else-if="stripeEnabled && hasSubscription && choices.length > 1"
          class="mb-4 text-sm text-base-content/70 membership-change-plan-note"
        >
          To change plan, use “Manage / cancel”: the change is made with your subscription, and your
          plan here follows it.
        </p>

        <div v-if="stripeEnabled" class="card-actions">
          <button
            class="btn btn-primary membership-start"
            :disabled="busy"
            @click="startCheckout('subscription')"
          >
            {{ enrolled ? 'Renew / add a subscription' : 'Start membership' }}
          </button>
          <button
            class="btn btn-outline membership-oneshot"
            :disabled="busy"
            @click="startCheckout('one_shot')"
          >
            Make a one-time payment
          </button>
          <button
            v-if="hasSubscription"
            class="btn btn-ghost membership-manage"
            :disabled="busy"
            @click="openPortal"
          >
            Manage / cancel
          </button>
        </div>
        <div v-else class="alert alert-info" role="note">
          <span>Online payment is not enabled. To pay your dues, please see an admin.</span>
        </div>
      </template>
    </div>
  </div>
</template>

<script setup lang="ts">
import { ref, computed, onMounted } from 'vue'
import { apiClient } from '@/utils/api'
import { useConfigStore } from '@/stores/config'

interface MembershipView {
  enrolled: boolean
  is_member: boolean
  balance: string
  currency: string
  next_due_at: string | null
  has_subscription: boolean
  plan_name: string
  plan_id: string
  due_period: string
  due_amount: string
  dues_exempt: boolean
}

/** A plan this member may look at: theirs, or one on offer (#275). */
interface MemberPlan {
  id: string
  name: string
  description: string
  due_amount: string
  due_period: string
  mine: boolean
  can_subscribe: boolean
}

interface RedirectResponse {
  url: string
}

const configStore = useConfigStore()

const enrolled = ref(false)
const isMember = ref(false)
const balance = ref('0.00')
const currency = ref('USD')
const nextDueAt = ref<string | null>(null)
const hasSubscription = ref(false)
const planName = ref('Membership')
const dueAmount = ref('')
const duePeriod = ref('monthly')
const duesExempt = ref(false)

const plans = ref<MemberPlan[]>([])
const chosenPlan = ref('')

/** The plans a checkout could be started for. */
const choices = computed(() => plans.value.filter((p) => p.can_subscribe))
/**
 * A choice is put to a member who has no subscription and more than one plan
 * to pick from. Someone already subscribed changes plan in the billing portal:
 * a second checkout would be a second subscription.
 */
const showChooser = computed(() => !hasSubscription.value && choices.value.length > 1)

function periodLabel(period: string): string {
  return { monthly: 'a month', quarterly: 'a quarter', yearly: 'a year' }[period] ?? period
}

const loading = ref(false)
const busy = ref(false)
const errorMessage = ref<string | null>(null)

const stripeEnabled = computed(() => configStore.stripeEnabled())

function formatDate(iso: string): string {
  const d = new Date(iso)
  return isNaN(d.getTime()) ? iso : d.toLocaleDateString()
}

async function fetchStatus() {
  loading.value = true
  errorMessage.value = null
  try {
    const res = await apiClient.get<MembershipView>('/membership')
    if (res.success && res.data) {
      enrolled.value = res.data.enrolled
      isMember.value = res.data.is_member
      balance.value = res.data.balance
      currency.value = res.data.currency
      nextDueAt.value = res.data.next_due_at
      hasSubscription.value = res.data.has_subscription
      planName.value = res.data.plan_name
      dueAmount.value = res.data.due_amount
      duePeriod.value = res.data.due_period
      duesExempt.value = res.data.dues_exempt
    } else {
      throw new Error(res.error || 'Failed to load membership')
    }
    // The plans on offer. Without them the card still works as it did before
    // there were plans: one membership, no choice.
    const offered = await apiClient.get<MemberPlan[]>('/membership/plans').catch(() => null)
    plans.value = offered?.success && offered.data ? offered.data : []
    const own = choices.value.find((p) => p.mine)
    chosenPlan.value = own?.id ?? choices.value[0]?.id ?? ''
  } catch (err: any) {
    errorMessage.value = err.message || 'Failed to load membership'
  } finally {
    loading.value = false
  }
}

async function startCheckout(mode: 'subscription' | 'one_shot') {
  busy.value = true
  errorMessage.value = null
  try {
    // The plan is named only when the member was shown a choice; otherwise
    // the server sells their own plan, as it always has.
    const body =
      mode === 'subscription' && showChooser.value && chosenPlan.value
        ? { mode, plan_id: chosenPlan.value }
        : { mode }
    const res = await apiClient.post<RedirectResponse>('/stripe/checkout', body)
    if (res.success && res.data?.url) {
      window.location.href = res.data.url
    } else {
      throw new Error(res.error || 'Failed to start checkout')
    }
  } catch (err: any) {
    errorMessage.value = err.message || 'Failed to start checkout'
    busy.value = false
  }
}

async function openPortal() {
  busy.value = true
  errorMessage.value = null
  try {
    const res = await apiClient.post<RedirectResponse>('/stripe/portal', {})
    if (res.success && res.data?.url) {
      window.location.href = res.data.url
    } else {
      throw new Error(res.error || 'Failed to open billing portal')
    }
  } catch (err: any) {
    errorMessage.value = err.message || 'Failed to open billing portal'
    busy.value = false
  }
}

onMounted(fetchStatus)
</script>
