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
            </tr>
          </tbody>
        </table>
      </div>
      <p v-if="status" class="text-sm text-base-content/70">
        A reminder every {{ status.reminder_days }} days, at most {{ status.reminder_max }}, after
        the first email.
      </p>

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
import type { OnboardingMailPreview, OnboardingStatus } from '@/utils/api'

const status = ref<OnboardingStatus | null>(null)
const error = ref<string | null>(null)
const previews = ref<OnboardingMailPreview[] | null>(null)
const previewError = ref<string | null>(null)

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

onMounted(async () => {
  const res = await membershipAdminApi.onboarding()
  if (res.success && res.data) status.value = res.data
  else error.value = res.error ?? 'Failed to load who is waiting'
})
</script>
