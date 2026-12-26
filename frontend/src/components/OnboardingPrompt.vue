<template>
  <!-- #298: a member the onboarding gate holds is told, first thing, what
       their door access waits on and where to go. Nothing for anyone else. -->
  <div
    v-if="waiting"
    role="status"
    class="alert alert-warning mb-8 flex flex-wrap items-center justify-between gap-4"
    data-test="onboarding-prompt"
  >
    <div>
      <h2 class="font-bold">Sign the membership waiver to activate your access</h2>
      <p class="text-sm">Your membership is paid. Your card opens the doors once you finish.</p>
    </div>
    <router-link to="/onboarding" class="btn btn-sm">Finish onboarding</router-link>
  </div>
</template>

<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { apiClient } from '@/utils/api'
import { useAuthStore } from '@/stores/auth'
import { useConfigStore } from '@/stores/config'

const authStore = useAuthStore()
const configStore = useConfigStore()
const waiting = ref(false)

onMounted(async () => {
  if (!authStore.isAuthenticated || !configStore.membershipEnabled()) return
  try {
    const res = await apiClient.get<{ onboarding_waiting?: boolean }>('/membership')
    waiting.value = res.success && res.data?.onboarding_waiting === true
  } catch {
    // The prompt is a nudge; a failed read shows nothing rather than an error.
    waiting.value = false
  }
})
</script>
