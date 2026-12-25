<template>
  <div class="container mx-auto max-w-3xl px-4 py-8 space-y-6">
    <header class="space-y-1">
      <p class="text-xs uppercase tracking-wide text-base-content/60">Onboarding</p>
      <h1 class="text-3xl font-bold">Finish onboarding</h1>
      <p class="text-base-content/70">
        Every new member finishes these steps. Your card opens the doors the moment the last one is
        done.
      </p>
    </header>

    <div v-if="loading" class="loading-state text-base-content/70">Loading…</div>
    <div v-else-if="error" role="alert" class="alert alert-error">{{ error }}</div>

    <template v-else-if="course">
      <div
        v-if="course.state === 'complete'"
        role="status"
        class="alert alert-success"
        data-test="onboarding-complete"
      >
        You have finished onboarding. Your access is active.
      </div>
      <p v-else-if="course.state === 'no_course'" data-test="onboarding-none">
        This space has no onboarding steps.
      </p>

      <ol v-if="course.steps.length" class="space-y-3" aria-label="Onboarding steps">
        <li
          v-for="s in course.steps"
          :key="s.step.id"
          class="rounded-lg border p-4 flex flex-wrap items-center justify-between gap-3"
          :class="done(s) ? 'border-success bg-success/10' : 'border-base-300'"
          :data-test="`onboarding-step-${s.step.id}`"
          :data-done="done(s) ? 'yes' : 'no'"
        >
          <div class="space-y-1">
            <div class="font-medium">{{ s.step.step_name }}</div>
            <p v-if="s.step.description" class="text-sm text-base-content/70">
              {{ s.step.description }}
            </p>
            <p v-if="!done(s) && s.step.kind !== 'signature'" class="text-sm text-base-content/70">
              A member of staff signs this one off with you.
            </p>
          </div>
          <span v-if="done(s)" class="badge badge-success">Done</span>
          <router-link
            v-else-if="s.step.kind === 'signature'"
            :to="`/sign/${s.step.id}`"
            class="btn btn-primary btn-sm"
            >Sign</router-link
          >
          <span v-else class="badge badge-ghost">To do</span>
        </li>
      </ol>
    </template>
  </div>
</template>

<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { trainingApi } from '@/utils/api'
import type { SpaceCourseOverview, TrainingStepWithProgress } from '@/types'
import { TrainingStatus } from '@/types'

const course = ref<SpaceCourseOverview | null>(null)
const loading = ref(true)
const error = ref<string | null>(null)

/**
 * A step is done when completed and not expired -- the server's own rule for
 * the course (models::course_state), so the page and the gate agree.
 */
function done(s: TrainingStepWithProgress): boolean {
  const p = s.user_progress
  if (p?.status !== TrainingStatus.Completed) return false
  return !p.expires_at || new Date(p.expires_at).getTime() > Date.now()
}

onMounted(async () => {
  const res = await trainingApi.getSpaceCourseOverview()
  if (res.success && res.data) course.value = res.data
  else error.value = res.error ?? "Failed to load the space's course"
  loading.value = false
})
</script>
