<template>
  <div class="card bg-base-100 shadow-xl mb-6" data-testid="membership-plans">
    <div class="card-body">
      <div class="flex items-center justify-between gap-2">
        <h2 class="card-title">Plans</h2>
        <button class="btn btn-sm btn-primary new-plan" :disabled="busy" @click="startCreate">
          New plan
        </button>
      </div>
      <p class="text-base-content/70">
        What members pay, how often, and the tier it gives them. The default plan is set in the
        server configuration; other plans are kept here.
      </p>

      <div v-if="errorMessage" class="alert alert-error" role="alert">
        <span>{{ errorMessage }}</span>
      </div>
      <div v-if="notice" class="alert alert-success" role="status">
        <span>{{ notice }}</span>
      </div>

      <div class="overflow-x-auto">
        <table class="table table-sm">
          <thead>
            <tr>
              <th>Plan</th>
              <th>Dues</th>
              <th>Tier</th>
              <th>Good standing</th>
              <th>Lapsed</th>
              <th>Exempt</th>
              <th>On an override</th>
              <th></th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="plan in plans" :key="plan.id" :data-plan-id="plan.id">
              <td>
                <div class="font-medium">{{ plan.name }}</div>
                <div class="flex flex-wrap gap-1 mt-1">
                  <span v-if="plan.is_default" class="badge badge-sm badge-neutral">default</span>
                  <span v-if="plan.archived" class="badge badge-sm badge-warning">archived</span>
                  <span v-if="plan.offered" class="badge badge-sm badge-info">offered</span>
                  <span v-else class="badge badge-sm badge-ghost">by admin only</span>
                  <span
                    v-if="!plan.checkout_price"
                    class="badge badge-sm badge-ghost"
                    title="No Stripe price: members cannot subscribe to this plan online"
                  >
                    no Stripe price
                  </span>
                </div>
              </td>
              <td class="plan-dues">{{ plan.due_amount }} {{ periodLabel(plan.due_period) }}</td>
              <td>
                {{ tiersStore.label(plan.member_role) }}
                <div class="text-xs text-base-content/60">
                  lapses to {{ tiersStore.label(plan.lapsed_role) }}
                </div>
                <div
                  v-if="plan.extra_roles.length"
                  class="text-xs text-base-content/60 plan-extra-roles"
                >
                  plus {{ plan.extra_roles.join(', ') }}
                </div>
              </td>
              <td class="plan-good">{{ plan.enrolled }}</td>
              <td class="plan-lapsed">{{ plan.lapsed }}</td>
              <td class="plan-exempt">{{ plan.exempt }}</td>
              <td class="plan-overridden">{{ plan.overridden }}</td>
              <td class="text-right whitespace-nowrap">
                <button class="btn btn-xs edit-plan" :disabled="busy" @click="startEdit(plan)">
                  Edit
                </button>
                <button
                  v-if="!plan.is_default"
                  class="btn btn-xs btn-ghost archive-plan"
                  :disabled="busy"
                  @click="archive(plan)"
                >
                  {{ plan.archived ? 'Restore' : 'Archive' }}
                </button>
                <button
                  v-if="!plan.is_default && plan.enrolled + plan.assigned === 0"
                  class="btn btn-xs btn-ghost text-error delete-plan"
                  :disabled="busy"
                  @click="remove(plan)"
                >
                  Delete
                </button>
              </td>
            </tr>
            <tr v-if="!plans.length">
              <td colspan="8" class="text-base-content/60">No plans loaded.</td>
            </tr>
          </tbody>
        </table>
      </div>

      <form v-if="editing" class="plan-form border-t border-base-200 pt-4 mt-2" @submit.prevent>
        <h3 class="font-medium mb-2">
          {{ editing.id ? `Edit ${editing.name}` : 'New plan' }}
        </h3>

        <p v-if="editing.is_default" class="text-sm text-base-content/70 mb-2">
          The default plan's name, dues, period and tiers are set in the server configuration. Here
          you can change whether members may choose it, the extra roles it grants, and add further
          Stripe prices that mean it.
        </p>

        <div v-if="!editing.is_default" class="grid grid-cols-1 sm:grid-cols-2 gap-3">
          <label class="form-control">
            <span class="label-text">Name</span>
            <input v-model="form.name" type="text" class="input input-bordered plan-name" />
          </label>
          <label class="form-control">
            <span class="label-text">Description</span>
            <input
              v-model="form.description"
              type="text"
              class="input input-bordered plan-description"
            />
          </label>
          <label class="form-control">
            <span class="label-text">Dues per period</span>
            <input
              v-model="form.due_amount"
              type="text"
              inputmode="decimal"
              class="input input-bordered plan-amount"
              placeholder="25.00"
            />
          </label>
          <label class="form-control">
            <span class="label-text">Period</span>
            <select v-model="form.due_period" class="select select-bordered plan-period">
              <option value="monthly">Monthly</option>
              <option value="quarterly">Quarterly</option>
              <option value="yearly">Yearly</option>
            </select>
          </label>
          <label class="form-control">
            <span class="label-text">Tier while paid up</span>
            <select v-model="form.member_role" class="select select-bordered plan-member-role">
              <option v-for="t in tiersStore.billable" :key="t.name" :value="t.name">
                {{ tiersStore.label(t.name) }}
              </option>
            </select>
          </label>
          <label class="form-control">
            <span class="label-text">Tier after a lapse</span>
            <select v-model="form.lapsed_role" class="select select-bordered plan-lapsed-role">
              <option v-for="t in tiersStore.below(form.member_role)" :key="t.name" :value="t.name">
                {{ tiersStore.label(t.name) }}
              </option>
            </select>
          </label>
        </div>

        <fieldset class="mt-2" data-testid="plan-extra-roles">
          <legend class="label-text">
            Extra roles while paid up, taken back on a lapse. Roles given by hand are left alone.
          </legend>
          <div class="flex flex-wrap gap-3 mt-1">
            <label
              v-for="name in roleChoices"
              :key="name"
              class="label cursor-pointer justify-start gap-1"
            >
              <input
                v-model="form.extra_roles"
                type="checkbox"
                class="checkbox checkbox-sm plan-extra-role"
                :value="name"
                :data-role="name"
              />
              <span class="label-text">{{ name }}</span>
            </label>
            <span v-if="!roleChoices.length" class="text-sm text-base-content/60">
              No roles besides the tiers exist yet.
            </span>
          </div>
        </fieldset>

        <label class="label cursor-pointer justify-start gap-2 mt-2">
          <input v-model="form.offered" type="checkbox" class="checkbox plan-offered" />
          <span class="label-text">Members may choose this plan themselves</span>
        </label>

        <label class="form-control mt-2">
          <span class="label-text">
            Stripe prices that mean this plan, one per line{{
              editing.is_default ? ' (besides the configured one)' : ''
            }}
          </span>
          <textarea
            v-model="form.prices"
            class="textarea textarea-bordered font-mono plan-prices"
            rows="2"
            placeholder="price_…"
          ></textarea>
        </label>
        <label v-if="!editing.is_default" class="form-control mt-2">
          <span class="label-text">Price a new checkout sells</span>
          <select v-model="form.checkout_price" class="select select-bordered plan-checkout-price">
            <option value="">None: cannot be subscribed to online</option>
            <option v-for="p in formPrices" :key="p" :value="p">{{ p }}</option>
          </select>
        </label>

        <div
          v-if="affects"
          class="alert alert-warning mt-3 plan-affects"
          role="alert"
          data-testid="plan-affects"
        >
          <span>{{ affects }}</span>
        </div>

        <div class="flex gap-2 mt-3">
          <button class="btn btn-primary save-plan" :disabled="busy" @click="save">
            {{ affects && !confirmed ? 'Save anyway' : 'Save' }}
          </button>
          <button class="btn btn-ghost cancel-plan" :disabled="busy" @click="editing = null">
            Cancel
          </button>
        </div>
      </form>
    </div>
  </div>
</template>

<script setup lang="ts">
// Membership plans (#274): the admin's list, with each plan's members by
// standing, and the editor for a plan's terms and Stripe prices.
//
// One rule shapes the editor: a change to what a plan charges or grants is a
// change to every member on it, so the form says how many before it saves and
// takes a second press to go through.
import { computed, onMounted, reactive, ref } from 'vue'
import { membershipAdminApi, rbacApi, type MembershipPlan } from '@/utils/api'
import { useTiersStore } from '@/stores/tiers'

const plans = ref<MembershipPlan[]>([])
const busy = ref(false)
const errorMessage = ref<string | null>(null)
const notice = ref<string | null>(null)
/** Every role that is not a tier: what a plan may name as an extra role. */
const catalogRoles = ref<string[]>([])
const TIERS = ['guest', 'historical', 'active', 'staff', 'admin']

/** The plan being edited; an empty id is a plan being created. */
const editing = ref<Pick<MembershipPlan, 'id' | 'name' | 'is_default'> | null>(null)
const confirmed = ref(false)
// The tiers a plan may give and lapse to come from the server (#301).
const tiersStore = useTiersStore()
/** A new plan starts on the member tier, lapsing to the tier below it. */
const defaultRoles = () => {
  const member = tiersStore.member?.name ?? ''
  return { member_role: member, lapsed_role: tiersStore.below(member)[0]?.name ?? '' }
}

const form = reactive({
  name: '',
  description: '',
  due_amount: '',
  due_period: 'monthly',
  member_role: '',
  lapsed_role: '',
  offered: false,
  prices: '',
  checkout_price: '',
  extra_roles: [] as string[],
})

const emit = defineEmits<{ (e: 'changed'): void }>()

function periodLabel(period: string): string {
  return { monthly: 'a month', quarterly: 'a quarter', yearly: 'a year' }[period] ?? period
}

/** The prices typed into the form: trimmed, blank lines dropped. */
const formPrices = computed(() =>
  form.prices
    .split('\n')
    .map((p) => p.trim())
    .filter((p) => p.length > 0)
)

/** The roles offered as extras: the catalog's, and any the plan names already. */
const roleChoices = computed(() =>
  [...new Set([...catalogRoles.value, ...form.extra_roles])].sort()
)

function rolesChanged(was: MembershipPlan | null): boolean {
  const before = [...(was?.extra_roles ?? [])].sort()
  return before.join('\n') !== [...form.extra_roles].sort().join('\n')
}

const original = computed(() => plans.value.find((p) => p.id === editing.value?.id) ?? null)

/**
 * What saving would do to people already on the plan, or null when it would
 * do nothing to anyone. Dues and period reach enrolled members at their next
 * renewal; a tier change moves them at once.
 */
const affects = computed<string | null>(() => {
  const was = original.value
  if (!was || was.enrolled === 0) return null
  const changes: string[] = []
  // The default plan's terms are the configuration's: only its roles change here.
  const terms = !was.is_default
  if (terms && (form.due_amount.trim() !== was.due_amount || form.due_period !== was.due_period)) {
    changes.push('what they are charged from their next renewal')
  }
  if (terms && form.member_role !== was.member_role) {
    changes.push('their tier, at once')
  }
  if (terms && form.lapsed_role !== was.lapsed_role) {
    changes.push('the tier they drop to on a lapse')
  }
  if (rolesChanged(was)) {
    changes.push('their extra roles, at the next cycle')
  }
  if (!changes.length) return null
  const who = was.enrolled === 1 ? '1 enrolled member' : `${was.enrolled} enrolled members`
  return `This changes, for ${who}: ${changes.join('; ')}.`
})

async function load() {
  const res = await membershipAdminApi.listPlans()
  if (res.success && res.data) {
    plans.value = res.data
  } else {
    errorMessage.value = res.error || 'Failed to load plans'
  }
  const rbac = await rbacApi.config()
  if (rbac.success && rbac.data) {
    catalogRoles.value = rbac.data.roles.map((r) => r.name).filter((n) => !TIERS.includes(n))
  }
}

// The tiers are loaded on mount, before a plan can be started.
function startCreate() {
  editing.value = { id: '', name: '', is_default: false }
  Object.assign(form, {
    name: '',
    description: '',
    due_amount: '',
    due_period: 'monthly',
    ...defaultRoles(),
    offered: false,
    prices: '',
    checkout_price: '',
    extra_roles: [],
  })
  confirmed.value = false
  errorMessage.value = null
  notice.value = null
}

function startEdit(plan: MembershipPlan) {
  editing.value = { id: plan.id, name: plan.name, is_default: plan.is_default }
  Object.assign(form, {
    name: plan.name,
    description: plan.description,
    due_amount: plan.due_amount,
    due_period: plan.due_period,
    member_role: plan.member_role,
    lapsed_role: plan.lapsed_role,
    offered: plan.offered,
    prices: plan.prices
      .filter((p) => !p.from_config)
      .map((p) => p.price_id)
      .join('\n'),
    checkout_price: plan.is_default ? '' : (plan.checkout_price ?? ''),
    extra_roles: [...plan.extra_roles],
  })
  confirmed.value = false
  errorMessage.value = null
  notice.value = null
}

function pricesChanged(was: MembershipPlan | null): boolean {
  const before = (was?.prices ?? []).filter((p) => !p.from_config).map((p) => p.price_id)
  const beforeCheckout = was && !was.is_default ? (was.checkout_price ?? '') : ''
  return before.join('\n') !== formPrices.value.join('\n') || beforeCheckout !== form.checkout_price
}

async function save() {
  const target = editing.value
  if (!target) return
  // A change that reaches members takes a second press.
  if (affects.value && !confirmed.value) {
    confirmed.value = true
    return
  }
  busy.value = true
  errorMessage.value = null
  notice.value = null
  try {
    const was = original.value
    const terms = {
      name: form.name.trim(),
      description: form.description.trim(),
      due_amount: form.due_amount.trim(),
      due_period: form.due_period,
      member_role: form.member_role,
      lapsed_role: form.lapsed_role,
      offered: form.offered,
    }
    let planId = target.id
    if (!planId) {
      const made = await membershipAdminApi.createPlan(terms)
      if (!made.success || !made.data) throw new Error(made.error || 'Could not create the plan')
      planId = made.data.id
    } else {
      // The default plan's terms are the configuration's: only `offered` is sent.
      const body = target.is_default ? { offered: form.offered } : terms
      const saved = await membershipAdminApi.updatePlan(planId, body)
      if (!saved.success) throw new Error(saved.error || 'Could not save the plan')
    }
    if (pricesChanged(was)) {
      const priced = await membershipAdminApi.setPlanPrices(
        planId,
        formPrices.value,
        target.is_default ? null : form.checkout_price || null
      )
      if (!priced.success) {
        throw new Error(
          `The plan was saved, but its Stripe prices were not: ${priced.error || 'unknown error'}`
        )
      }
    }
    if (rolesChanged(was)) {
      const roled = await membershipAdminApi.setPlanRoles(planId, form.extra_roles)
      if (!roled.success) {
        throw new Error(
          `The plan was saved, but its extra roles were not: ${roled.error || 'unknown error'}`
        )
      }
    }
    notice.value = `Saved ${terms.name || target.name}.`
    editing.value = null
    emit('changed')
  } catch (err: any) {
    errorMessage.value = err.message || 'Could not save the plan'
  } finally {
    busy.value = false
    await load()
  }
}

async function archive(plan: MembershipPlan) {
  busy.value = true
  errorMessage.value = null
  const res = await membershipAdminApi.archivePlan(plan.id, !plan.archived)
  if (!res.success) errorMessage.value = res.error || 'Could not change the plan'
  busy.value = false
  await load()
}

async function remove(plan: MembershipPlan) {
  busy.value = true
  errorMessage.value = null
  const res = await membershipAdminApi.deletePlan(plan.id)
  if (!res.success) errorMessage.value = res.error || 'Could not delete the plan'
  busy.value = false
  await load()
  emit('changed')
}

defineExpose({ load })
onMounted(() => {
  void tiersStore.load()
  void load()
})
</script>
