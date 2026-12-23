<template>
  <div class="container mx-auto max-w-3xl px-4 py-8 space-y-6">
    <div v-if="loading" class="text-base-content/70">Loading…</div>
    <div v-else-if="error" role="alert" class="alert alert-error">{{ error }}</div>

    <template v-else-if="copy">
      <header class="space-y-1">
        <p class="text-xs uppercase tracking-wide text-base-content/60">Signed copy</p>
        <h1 class="text-3xl font-bold signed-title">{{ copy.signature.title }}</h1>
        <p class="text-sm text-base-content/70 signed-version">
          Version {{ copy.signature.version }}
          <span v-if="!copy.current" class="badge badge-warning badge-sm ml-1 not-current"
            >A newer version has been published</span
          >
        </p>
      </header>

      <!-- The version as it was signed, rendered by the server with comrak's
           defaults (server/src/visitor_documents.rs; pinned by
           tests/structure/markdown-rendering.spec.ts). -->
      <!-- eslint-disable vue/no-v-html -->
      <article
        class="prose max-w-none rounded-xl border border-base-300 p-6"
        v-html="copy.html"
      ></article>
      <!-- eslint-enable vue/no-v-html -->

      <section class="rounded-xl border border-base-300 p-6 space-y-3" aria-label="Signature">
        <div v-if="copy.signature.method === 'typed'" class="signed-typed">
          <span class="block text-xs text-base-content/60">Typed name</span>
          <span class="text-2xl italic">{{ copy.signature.typed_name }}</span>
        </div>
        <div v-else class="signed-drawn">
          <span class="block text-xs text-base-content/60">Drawn signature</span>
          <img
            v-if="drawingUrl"
            :src="drawingUrl"
            alt="The drawn signature"
            class="max-h-40 bg-white rounded"
          />
          <span v-else class="text-sm text-base-content/60">The drawing could not be loaded.</span>
        </div>
        <dl class="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-sm">
          <dt class="text-base-content/60">Signed</dt>
          <dd class="signed-at">{{ new Date(copy.signature.signed_at).toLocaleString() }}</dd>
          <dt class="text-base-content/60">Fingerprint</dt>
          <dd class="font-mono text-xs break-all">{{ copy.signature.sha256 }}</dd>
        </dl>
      </section>
    </template>
  </div>
</template>

<script setup lang="ts">
// #296: what a member signed, exactly as it was when they signed it, and how.
// The member sees their own; an admin with member_documents.view_signatures
// sees anyone's. Anyone else is told it does not exist.
import { onBeforeUnmount, onMounted, ref } from 'vue'
import { useRoute } from 'vue-router'
import { memberDocumentsApi, signatureDrawingUrl } from '@/utils/api'
import type { SignedCopy } from '@/types'

const route = useRoute()
const copy = ref<SignedCopy | null>(null)
const drawingUrl = ref<string | null>(null)
const loading = ref(true)
const error = ref<string | null>(null)

onMounted(async () => {
  const id = String(route.params.id)
  const res = await memberDocumentsApi.signedCopy(id)
  if (res.success && res.data) {
    copy.value = res.data
    if (res.data.has_drawing) drawingUrl.value = await signatureDrawingUrl(id)
  } else {
    error.value = res.error || 'Could not load this signature'
  }
  loading.value = false
})

onBeforeUnmount(() => {
  if (drawingUrl.value) URL.revokeObjectURL(drawingUrl.value)
})
</script>
