<template>
  <dialog class="modal modal-open" aria-labelledby="signing-docs-title">
    <div class="modal-box max-w-xl space-y-4">
      <h3 id="signing-docs-title" class="font-bold text-lg">
        Documents to sign: {{ step.step_name }}
      </h3>
      <p class="text-sm text-base-content/70">
        Pick from the documents written for members. They are signed in this order, each on its own.
        Write or change the documents themselves under Visitors › Documents.
      </p>

      <div v-if="loading" class="text-base-content/70">Loading…</div>
      <div v-else-if="error" role="alert" class="alert alert-error text-sm">{{ error }}</div>

      <template v-else>
        <p v-if="!pool.length" class="text-sm text-base-content/70 empty-pool">
          No documents are written for members yet. Make one for members (or both) first.
        </p>
        <ol v-if="chosen.length" class="space-y-2" aria-label="Chosen, in order">
          <li
            v-for="(id, i) in chosen"
            :key="id"
            class="flex items-center gap-2 rounded-lg border border-base-300 p-2 chosen-doc"
          >
            <span class="w-6 text-center text-sm text-base-content/60">{{ i + 1 }}</span>
            <span class="flex-1">{{ titleOf(id) }}</span>
            <button
              type="button"
              class="btn btn-xs btn-ghost move-up"
              :disabled="i === 0"
              :aria-label="`Move ${titleOf(id)} up`"
              @click="move(i, -1)"
            >
              ↑
            </button>
            <button
              type="button"
              class="btn btn-xs btn-ghost move-down"
              :disabled="i === chosen.length - 1"
              :aria-label="`Move ${titleOf(id)} down`"
              @click="move(i, 1)"
            >
              ↓
            </button>
            <button
              type="button"
              class="btn btn-xs btn-ghost remove-doc"
              :aria-label="`Remove ${titleOf(id)}`"
              @click="chosen.splice(i, 1)"
            >
              Remove
            </button>
          </li>
        </ol>
        <div v-if="unchosen.length" class="space-y-1">
          <span class="text-sm font-medium">Add</span>
          <div class="flex flex-wrap gap-2">
            <button
              v-for="d in unchosen"
              :key="d.id"
              type="button"
              class="btn btn-sm btn-outline add-doc"
              @click="chosen.push(d.id)"
            >
              {{ d.current.title }}
            </button>
          </div>
        </div>
        <div v-if="saveError" role="alert" class="alert alert-error text-sm">{{ saveError }}</div>
      </template>

      <div class="modal-action">
        <button type="button" class="btn" @click="$emit('close')">Cancel</button>
        <button
          type="button"
          class="btn btn-primary save-docs"
          :disabled="loading || busy"
          @click="save"
        >
          Save
        </button>
      </div>
    </div>
  </dialog>
</template>

<script setup lang="ts">
// #296: which documents a signing step asks for, from the pool written for
// members, in order. Signatures already made are never touched by a change.
import { computed, onMounted, ref } from 'vue'
import { memberDocumentsApi, visitorDocumentsApi } from '@/utils/api'
import type { TrainingStep, VisitorDocument } from '@/types'

const props = defineProps<{ step: TrainingStep }>()
const emit = defineEmits<{ (e: 'close'): void; (e: 'saved'): void }>()

const pool = ref<VisitorDocument[]>([])
const chosen = ref<string[]>([])
const loading = ref(true)
const busy = ref(false)
const error = ref<string | null>(null)
const saveError = ref<string | null>(null)

const unchosen = computed(() => pool.value.filter((d) => !chosen.value.includes(d.id)))

function titleOf(id: string): string {
  return pool.value.find((d) => d.id === id)?.current.title ?? 'A retired document'
}

function move(i: number, by: number) {
  const list = chosen.value
  const j = i + by
  const a = list[i]
  const b = list[j]
  if (a === undefined || b === undefined) return
  list[i] = b
  list[j] = a
}

onMounted(async () => {
  const [docs, step] = await Promise.all([
    visitorDocumentsApi.list(),
    memberDocumentsApi.step(props.step.id),
  ])
  if (!docs.success || !docs.data) {
    error.value = docs.error || 'Could not load the documents'
  } else {
    pool.value = docs.data.filter((d) => d.audience !== 'visitors' && !d.retired_at)
  }
  if (step.success && step.data) chosen.value = step.data.documents.map((d) => d.document_id)
  loading.value = false
})

async function save() {
  busy.value = true
  saveError.value = null
  const res = await memberDocumentsApi.setDocuments(props.step.id, [...chosen.value])
  if (res.success) emit('saved')
  else saveError.value = res.error || 'Could not save the documents'
  busy.value = false
}
</script>
