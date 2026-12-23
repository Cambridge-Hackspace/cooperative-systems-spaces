<template>
  <div v-if="rows.length" class="card bg-base-100 shadow" data-testid="signed-documents">
    <div class="card-body">
      <h2 class="card-title">Signed documents</h2>
      <ul class="divide-y divide-base-200">
        <li v-for="s in rows" :key="s.id" class="py-2 flex flex-wrap justify-between gap-2">
          <span>
            <router-link :to="`/signatures/${s.id}`" class="link font-medium signed-row">{{
              s.title
            }}</router-link>
            <span class="text-sm text-base-content/60"> · version {{ s.version }}</span>
          </span>
          <span class="text-sm text-base-content/60">
            {{ s.method === 'typed' ? 'Typed' : 'Drawn' }},
            {{ new Date(s.signed_at).toLocaleDateString() }}
          </span>
        </li>
      </ul>
    </div>
  </div>
</template>

<script setup lang="ts">
// #296: the documents a member has signed, each linked to its signed copy.
// Their own, or -- given a user id, for an admin who may see them -- anyone's.
// Nothing at all is shown when there are none, or they cannot be read.
import { onMounted, ref } from 'vue'
import { memberDocumentsApi } from '@/utils/api'
import type { SignatureSummary } from '@/types'

const props = defineProps<{ userId?: string }>()
const rows = ref<SignatureSummary[]>([])

onMounted(async () => {
  const res = props.userId
    ? await memberDocumentsApi.ofMember(props.userId)
    : await memberDocumentsApi.mine()
  if (res.success && res.data) rows.value = res.data
})
</script>
