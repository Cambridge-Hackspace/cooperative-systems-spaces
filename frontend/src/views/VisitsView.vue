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
              <span v-if="v.held_at" class="badge badge-info ml-1" data-test="held">held</span>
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
    <section class="mt-8" data-test="retention">
      <h2 class="text-xl font-semibold mb-2">Removed by retention</h2>
      <p class="text-sm text-base-content/70 mb-2">
        Visits are kept as long as the space's settings say, then removed by a daily sweep, except
        any that are held. What was removed is listed here, without who.
      </p>
      <button class="btn btn-sm mb-2" data-test="sweep" @click="sweep">Run the sweep now</button>
      <span v-if="swept" class="ml-2 text-sm" data-test="swept">{{ swept }}</span>
      <ul class="text-sm">
        <li v-for="t in removed" :key="t.visit_id" :data-test="`removed-${t.visit_id}`">
          A visit on {{ when(t.visited_at) }}, removed {{ when(t.removed_at) }}
        </li>
      </ul>
    </section>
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
import type { VisitSummary, VisitTombstone } from '@/types'

const PAGE = 50
const visits = ref<VisitSummary[]>([])
const loading = ref(false)
const more = ref(false)
const error = ref('')
const removed = ref<VisitTombstone[]>([])
const swept = ref('')

async function loadRemoved() {
  const r = await visitsApi.removed()
  if (r.success && r.data) removed.value = r.data
}

async function sweep() {
  const r = await visitsApi.sweep()
  if (r.success && r.data) {
    swept.value = `Removed ${r.data.visits} visit(s), ${r.data.signatures} signature(s) and ${r.data.photos} photo(s).`
    error.value = ''
    await Promise.all([load(), loadRemoved()])
  } else {
    error.value = r.error || 'The sweep did not run'
  }
}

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

onMounted(() => Promise.all([load(), loadRemoved()]))
</script>
