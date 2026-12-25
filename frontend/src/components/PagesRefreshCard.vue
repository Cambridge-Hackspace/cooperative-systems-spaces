<template>
  <!-- Refresh one set of pages from its Git repository (#306: the wiki's and
       the site's dashboard cards). The outcome shows in the card itself. -->
  <div class="card bg-base-100 shadow-xl">
    <div class="card-body">
      <h2 class="card-title">
        <svg class="w-6 h-6" fill="none" stroke="currentColor" viewBox="0 0 24 24">
          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" :d="icon" />
        </svg>
        {{ title }}
      </h2>
      <p>{{ blurb }}</p>
      <div
        v-if="message"
        role="status"
        class="alert text-sm"
        :class="succeeded ? 'alert-success' : 'alert-error'"
      >
        <span>{{ message }}</span>
      </div>
      <div class="card-actions justify-end">
        <button class="btn btn-secondary btn-sm" :disabled="refreshing" @click="run">
          <span v-if="refreshing" class="loading loading-spinner loading-sm"></span>
          <span v-else>{{ button }}</span>
        </button>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { onBeforeUnmount, ref } from 'vue'

const props = defineProps<{
  title: string
  blurb: string
  button: string
  /** The SVG path of the card's icon. */
  icon: string
  /** Sends the refresh: one of pagesAdminApi's, so its path stays a literal. */
  refresh: () => Promise<Response>
  /** What to say when the server succeeds without a message of its own. */
  done: string
  /** What to say when it fails without one. */
  failed: string
}>()

const refreshing = ref(false)
const message = ref('')
const succeeded = ref(false)
let clearTimer: ReturnType<typeof setTimeout> | undefined

async function run() {
  refreshing.value = true
  message.value = ''
  try {
    const response = await props.refresh()
    const result = (await response.json()) as {
      success?: boolean
      message?: string
      error?: string
    }
    succeeded.value = response.ok && !!result.success
    message.value = succeeded.value
      ? result.message || props.done
      : result.error || result.message || props.failed
  } catch (error) {
    succeeded.value = false
    message.value = error instanceof Error ? error.message : 'Network error occurred'
  } finally {
    refreshing.value = false
    // The outcome stays for five seconds, as it did below the dashboard.
    clearTimeout(clearTimer)
    clearTimer = setTimeout(() => {
      message.value = ''
    }, 5000)
  }
}

onBeforeUnmount(() => clearTimeout(clearTimer))
</script>
