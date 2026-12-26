<template>
  <!-- #298: who the onboarding gate holds, and the emails it would send. -->
  <div class="card bg-base-100 shadow" data-test="onboarding-waiting">
    <div class="card-body space-y-4">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <h2 class="card-title">Waiting to finish onboarding</h2>
        <div v-if="status" class="flex gap-2">
          <span class="badge" :class="status.required ? 'badge-warning' : 'badge-ghost'">
            Gate {{ status.required ? 'on' : 'off' }}
          </span>
          <span class="badge" :class="status.emails ? 'badge-info' : 'badge-ghost'">
            Emails {{ status.emails ? 'on' : 'off' }}
          </span>
        </div>
      </div>

      <div v-if="error" role="alert" class="alert alert-error">{{ error }}</div>
      <p v-else-if="status && status.waiting.length === 0" data-test="onboarding-nobody">
        Nobody is waiting.
      </p>
      <div v-else-if="status" class="overflow-x-auto">
        <table class="table table-sm">
          <thead>
            <tr>
              <th>Member</th>
              <th>Waiting since</th>
              <th>Days</th>
              <th>Emails sent</th>
              <th>Last reminded</th>
              <th>Deadline</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="w in status.waiting" :key="w.user_id" data-test="onboarding-row">
              <td>
                <div class="font-medium">{{ w.full_name || w.email }}</div>
                <div class="text-xs text-base-content/70">{{ w.email }}</div>
              </td>
              <td>{{ day(w.held_since) }}</td>
              <td>{{ w.days_waiting }}</td>
              <td>{{ w.emails_sent }}</td>
              <td>{{ w.last_reminded_at ? day(w.last_reminded_at) : '—' }}</td>
              <td>{{ w.deadline ? day(w.deadline) : '—' }}</td>
            </tr>
          </tbody>
        </table>
      </div>
      <p v-if="status" class="text-sm text-base-content/70">
        A reminder every {{ status.reminder_days }} days, at most {{ status.reminder_max }}, after
        the first email.
      </p>

      <!-- #299: the launch for existing members, counted before it is run. -->
      <section
        class="rounded-lg border border-base-300 p-4 space-y-3"
        data-test="onboarding-launch"
      >
        <h3 class="font-semibold">Launch for existing members</h3>
        <p class="text-sm text-base-content/70">
          Gives every member who has not signed a grace period: their access stands until the
          deadline while they are asked to sign. Run it once the waiver is published, before the
          gate is switched on. Nobody is emailed unless onboarding emails are on.
        </p>
        <button
          v-if="!plan"
          type="button"
          class="btn btn-sm"
          data-test="onboarding-dry-run"
          :disabled="launching"
          @click="dryRun"
        >
          Count who it would move
        </button>
        <div v-if="plan" class="space-y-2" data-test="onboarding-plan">
          <ul class="text-sm list-disc ml-5">
            <li>{{ plan.members }} members now</li>
            <li>{{ plan.already_finished }} have already signed</li>
            <li v-if="plan.already_in_grace">
              {{ plan.already_in_grace }} already have a deadline
            </li>
            <li data-test="onboarding-plan-moves">
              {{ plan.to_be_given_grace }} would be given until {{ day(plan.deadline) }}
            </li>
            <li>
              Emails are
              {{ plan.emails_on ? 'on: they will be emailed' : 'off: nobody is emailed' }}
            </li>
          </ul>
          <div class="flex gap-2">
            <button
              type="button"
              class="btn btn-sm btn-warning"
              data-test="onboarding-launch-confirm"
              :disabled="launching || plan.to_be_given_grace === 0"
              @click="launch"
            >
              Launch: give {{ plan.to_be_given_grace }} members grace
            </button>
            <button type="button" class="btn btn-sm btn-ghost" @click="plan = null">Cancel</button>
          </div>
        </div>
        <div
          v-if="launched"
          role="status"
          class="alert alert-success"
          data-test="onboarding-launched"
        >
          Launched: {{ launched.given_grace }} members have until {{ day(launched.deadline) }}.
        </div>
        <div v-if="launchError" role="alert" class="alert alert-error">{{ launchError }}</div>
      </section>

      <div>
        <button
          type="button"
          class="btn btn-sm"
          data-test="onboarding-preview"
          @click="togglePreview"
        >
          {{ previews ? 'Hide the emails' : 'Read the emails as they would be sent' }}
        </button>
      </div>
      <div v-if="previewError" role="alert" class="alert alert-error">{{ previewError }}</div>
      <article
        v-for="p in previews ?? []"
        :key="p.kind"
        class="rounded-lg border border-base-300 p-4 space-y-2"
        :data-test="`onboarding-mail-${p.kind}`"
      >
        <div class="text-xs uppercase tracking-wide text-base-content/60">
          {{ p.kind === 'first' ? 'First email' : `Reminder (up to ${p.of})` }}
        </div>
        <div class="font-medium">{{ p.subject }}</div>
        <pre class="whitespace-pre-wrap text-sm font-sans">{{ p.body }}</pre>
      </article>
    </div>
  </div>
</template>

<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { membershipAdminApi } from '@/utils/api'
import type { OnboardingLaunch, OnboardingMailPreview, OnboardingStatus } from '@/utils/api'

const status = ref<OnboardingStatus | null>(null)
const error = ref<string | null>(null)
const previews = ref<OnboardingMailPreview[] | null>(null)
const previewError = ref<string | null>(null)

const plan = ref<OnboardingLaunch | null>(null)
const launched = ref<OnboardingLaunch | null>(null)
const launching = ref(false)
const launchError = ref<string | null>(null)

/** #299: count first; the launch is a second, deliberate press. */
async function dryRun() {
  launching.value = true
  launchError.value = null
  launched.value = null
  const res = await membershipAdminApi.launchOnboarding(true)
  launching.value = false
  if (res.success && res.data) plan.value = res.data
  else launchError.value = res.error ?? 'Failed to count who the launch would move'
}

async function launch() {
  launching.value = true
  launchError.value = null
  const res = await membershipAdminApi.launchOnboarding(false)
  launching.value = false
  if (res.success && res.data) {
    launched.value = res.data
    plan.value = null
    await load()
  } else {
    launchError.value = res.error ?? 'The launch failed'
  }
}

function day(at: string): string {
  return new Date(at).toLocaleDateString()
}

async function togglePreview() {
  if (previews.value) {
    previews.value = null
    return
  }
  const res = await membershipAdminApi.onboardingPreview()
  if (res.success && res.data) {
    previewError.value = null
    previews.value = res.data
  } else {
    previewError.value = res.error ?? 'Failed to load the emails'
  }
}

async function load() {
  const res = await membershipAdminApi.onboarding()
  if (res.success && res.data) status.value = res.data
  else error.value = res.error ?? 'Failed to load who is waiting'
}

onMounted(load)
</script>
