<template>
  <div class="container mx-auto p-4 max-w-4xl">
    <div class="text-sm breadcrumbs mb-2 print:hidden">
      <ul>
        <li><router-link to="/admin">Admin</router-link></li>
        <li><router-link to="/admin/visitors/visits">Visits</router-link></li>
        <li>{{ visit?.visitor_name }}</li>
      </ul>
    </div>
    <div v-if="error" class="alert alert-error mb-4" role="alert" data-test="error">
      <span>{{ error }}</span>
    </div>
    <template v-if="visit">
      <h1 class="text-3xl font-bold" data-test="name">{{ visit.visitor_name }}</h1>
      <p class="mb-4">
        Signed in at {{ visit.kiosk }}, {{ when(visit.created_at) }}.
        <span v-if="visit.minor" data-test="minor"
          >Under 18: signed for by {{ visit.guardian_name }}.</span
        >
      </p>
      <div class="mb-4 print:hidden" data-test="hold">
        <p v-if="visit.held_at" class="alert alert-info" data-test="held">
          Held since {{ when(visit.held_at) }}: {{ visit.hold_reason }}. Retention keeps it whole
          until it is released.
          <button class="btn btn-sm" data-test="release" @click="release">Release</button>
        </p>
        <form v-else class="flex flex-wrap gap-2" @submit.prevent="hold">
          <input
            id="hold-reason"
            v-model="holdReason"
            class="input input-bordered input-sm flex-1"
            placeholder="Why it is kept: the incident"
            required
          />
          <button class="btn btn-sm" type="submit" data-test="hold-button">
            Hold it against retention
          </button>
        </form>
      </div>
      <p v-if="visit.media_removed_at" class="mb-4 text-sm" data-test="media-removed">
        Retention removed its signature or photo on {{ when(visit.media_removed_at) }}.
      </p>
      <p v-if="visit.email || visit.phone" class="mb-4 text-sm">
        {{ [visit.email, visit.phone].filter(Boolean).join(' · ') }}
      </p>

      <div v-if="!allVerified" class="alert alert-warning mb-4" role="alert" data-test="unverified">
        <span
          >The text of a document does not match the digest recorded when it was agreed to. Do not
          rely on this record; tell an administrator.</span
        >
      </div>

      <section
        v-for="a in visit.agreements"
        :key="a.version_id"
        class="mb-6 border-b pb-4"
        :data-test="`agreement-${a.slug}`"
      >
        <h2 class="text-xl font-semibold">
          {{ a.title }} <span class="text-sm font-normal">(version {{ a.version }})</span>
        </h2>
        <p class="font-semibold my-2">{{ answerWords(a) }}</p>
        <!-- Rendered by the server with comrak, raw HTML never passed through:
             see frontend/tests/structure/markdown-rendering.spec.ts. -->
        <!-- eslint-disable-next-line vue/no-v-html -->
        <div class="prose max-w-none" v-html="a.html"></div>
        <p class="text-xs text-base-content/60 mt-2 break-all">SHA-256 {{ a.sha256 }}</p>
      </section>

      <section class="space-y-4">
        <div v-for="m in visit.media" :key="m" :data-test="`media-${m}`">
          <h2 class="text-xl font-semibold">
            {{ m === 'photo' ? 'Security photo' : 'Signature' }}
          </h2>
          <img
            v-if="shown[m]"
            :src="`/api/admin/visitors/visits/${visit.id}/media/${m}`"
            :alt="m === 'photo' ? 'Security photo' : 'Signature'"
            class="max-w-md border rounded"
          />
          <button
            v-else
            class="btn btn-sm print:hidden"
            :data-test="`show-${m}`"
            @click="shown[m] = true"
          >
            Show it (this is recorded)
          </button>
        </div>
        <p v-if="visit.photo_status && visit.photo_status !== 'taken'" data-test="no-photo">
          No security photo:
          {{ visit.photo_status === 'denied' ? 'the camera was refused' : 'no camera' }}.
        </p>
      </section>
      <button class="btn mt-6 print:hidden" @click="print">Print</button>
    </template>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, reactive, ref } from 'vue'
import { useRoute } from 'vue-router'
import { visitsApi } from '@/utils/api'
import type { VisitAgreement, VisitRecord } from '@/types'

const route = useRoute()
const visit = ref<VisitRecord | null>(null)
const error = ref('')
/** Media is fetched only when asked for: every view is audited. */
const shown = reactive<Record<string, boolean>>({})
const holdReason = ref('')

async function hold() {
  if (!visit.value) return
  const r = await visitsApi.hold(visit.value.id, holdReason.value.trim())
  if (r.success && r.data) {
    visit.value = { ...visit.value, held_at: r.data.held_at, hold_reason: r.data.hold_reason }
    holdReason.value = ''
    error.value = ''
  } else {
    error.value = r.error || 'The visit was not held'
  }
}

async function release() {
  if (!visit.value) return
  const r = await visitsApi.release(visit.value.id)
  if (r.success) {
    visit.value = { ...visit.value, held_at: null, hold_reason: null }
    error.value = ''
  } else {
    error.value = r.error || 'The visit was not released'
  }
}

const allVerified = computed(() => visit.value?.agreements.every((a) => a.verified) ?? true)
const when = (iso: string) =>
  new Date(iso).toLocaleString('en-US', { dateStyle: 'long', timeStyle: 'short' })
function answerWords(a: VisitAgreement): string {
  switch (a.answer) {
    case 'agreed':
      return 'Agreed.'
    case 'yes':
      return 'Answered yes.'
    case 'no':
      return 'Answered no.'
    default:
      return 'Shown.'
  }
}
function print() {
  window.print()
}

onMounted(async () => {
  const r = await visitsApi.get(String(route.params.id))
  if (r.success && r.data) visit.value = r.data
  else error.value = r.error || 'The visit could not be loaded'
})
</script>
