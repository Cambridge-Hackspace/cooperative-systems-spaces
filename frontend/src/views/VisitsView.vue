<template>
  <div class="container mx-auto p-4 max-w-5xl">
    <div class="text-sm breadcrumbs mb-2">
      <ul>
        <li><router-link to="/admin">Admin</router-link></li>
        <li><router-link to="/admin/visitors">Visitors</router-link></li>
        <li>Visits</li>
      </ul>
    </div>
    <h1 class="text-3xl font-bold mb-4">Visits</h1>
    <div v-if="error" class="alert alert-error mb-4" role="alert" data-test="error">
      <span>{{ error }}</span>
    </div>
    <p v-if="!loading && visits.length === 0 && !error" data-test="empty">No visits yet.</p>
    <div v-else class="overflow-x-auto">
      <table class="table table-sm">
        <thead>
          <tr>
            <th>When</th>
            <th>Who</th>
            <th>Where</th>
            <th>Photo</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="v in visits" :key="v.id" :data-test="`visit-${v.id}`">
            <td>{{ when(v.created_at) }}</td>
            <td>
              <router-link :to="`/admin/visitors/visits/${v.id}`" class="link">{{
                v.visitor_name
              }}</router-link>
              <span v-if="v.minor" class="badge badge-warning ml-1"
                >under 18, signed by {{ v.guardian_name }}</span
              >
            </td>
            <td>{{ v.kiosk }}</td>
            <td>{{ photoWords(v.photo_status) }}</td>
          </tr>
        </tbody>
      </table>
    </div>
    <button
      v-if="more"
      class="btn btn-sm mt-4"
      :disabled="loading"
      data-test="more"
      @click="load(true)"
    >
      Older visits
    </button>
  </div>
</template>

<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { visitsApi } from '@/utils/api'
import type { VisitSummary } from '@/types'

const PAGE = 50
const visits = ref<VisitSummary[]>([])
const loading = ref(false)
const more = ref(false)
const error = ref('')

const when = (iso: string) =>
  new Date(iso).toLocaleString('en-US', { dateStyle: 'medium', timeStyle: 'short' })
const photoWords = (s: VisitSummary['photo_status']) =>
  s === 'taken'
    ? 'taken'
    : s === 'denied'
      ? 'camera refused'
      : s === 'unavailable'
        ? 'no camera'
        : ''

async function load(older = false) {
  loading.value = true
  const r = await visitsApi.list(older ? visits.value.at(-1)?.created_at : undefined)
  loading.value = false
  if (r.success && r.data) {
    visits.value = older ? [...visits.value, ...r.data] : r.data
    more.value = r.data.length === PAGE
    error.value = ''
  } else {
    error.value = r.error || 'The visits could not be loaded'
  }
}

onMounted(() => load())
</script>
