<template>
  <div class="card bg-base-100 shadow mb-6" data-test="visitor-pass">
    <div class="card-body">
      <h2 class="card-title">Your visitor pass</h2>
      <p class="text-sm text-base-content/70">
        Show this at the visitor kiosk instead of signing in from the start: it recognizes you and
        asks only what is new. A pass is a secret, like a card. Anyone holding it is taken for you
        at the kiosk.
      </p>
      <div v-if="error" class="alert alert-error" role="alert" data-test="pass-error">
        <span>{{ error }}</span>
      </div>
      <div v-if="shown" class="space-y-2" data-test="pass-shown">
        <img :src="shown" alt="Your visitor pass" class="w-56 border rounded" />
        <p class="text-sm">
          This is shown once. Save or print it now: CS:S keeps only a fingerprint of it.
        </p>
      </div>
      <p v-else-if="active" class="text-sm" data-test="pass-active">
        You have a pass, made {{ when(issuedAt) }}.
      </p>
      <p v-else class="text-sm" data-test="pass-none">You have no pass.</p>
      <div class="card-actions">
        <button class="btn btn-sm btn-primary" data-test="pass-issue" @click="issue">
          {{ active ? 'Make a new pass (the old one stops working)' : 'Make a pass' }}
        </button>
        <button v-if="active" class="btn btn-sm" data-test="pass-revoke" @click="revoke">
          Stop my pass working
        </button>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { onMounted, ref } from 'vue'
import QRCode from 'qrcode'
import { visitorPassApi } from '@/utils/api'

const active = ref(false)
const issuedAt = ref<string | null>(null)
const shown = ref('')
const error = ref('')

const when = (iso: string | null) =>
  iso ? new Date(iso).toLocaleDateString('en-US', { dateStyle: 'medium' }) : ''

async function load() {
  const r = await visitorPassApi.mine()
  if (r.success && r.data) {
    active.value = r.data.active
    issuedAt.value = r.data.issued_at
  }
}

async function issue() {
  const r = await visitorPassApi.issue()
  if (r.success && r.data) {
    shown.value = await QRCode.toDataURL(r.data.pass, { margin: 1, width: 256 })
    active.value = true
    issuedAt.value = r.data.issued_at
    error.value = ''
  } else {
    error.value = r.error || 'No pass was made'
  }
}

async function revoke() {
  const r = await visitorPassApi.revoke()
  if (r.success) {
    active.value = false
    shown.value = ''
    error.value = ''
  } else {
    error.value = r.error || 'The pass was not stopped'
  }
}

onMounted(load)
</script>
