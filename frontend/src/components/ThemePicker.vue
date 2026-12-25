<template>
  <div class="card bg-base-100 shadow-xl">
    <div class="card-body">
      <h2 class="card-title text-2xl mb-4">
        <svg class="w-6 h-6" fill="none" stroke="currentColor" viewBox="0 0 24 24">
          <path
            stroke-linecap="round"
            stroke-linejoin="round"
            stroke-width="2"
            d="M7 21a4 4 0 01-4-4V5a2 2 0 012-2h4a2 2 0 012 2v12a4 4 0 01-4 4zm0 0h12a2 2 0 002-2v-4a2 2 0 00-2-2h-2.343M11 7.343l1.657-1.657a2 2 0 012.828 0l2.829 2.829a2 2 0 010 2.828l-8.486 8.485M7 17h.01"
          />
        </svg>
        Theme Preference
      </h2>

      <p class="text-base-content/70 mb-4">
        Choose your preferred color theme. Your selection will be applied across the app.
      </p>

      <!-- Success message -->
      <div v-if="successMessage" class="alert alert-success mb-4">
        <svg class="w-6 h-6" fill="none" stroke="currentColor" viewBox="0 0 24 24">
          <path
            stroke-linecap="round"
            stroke-linejoin="round"
            stroke-width="2"
            d="M9 12l2 2 4-4m6 2a9 9 0 11-18 0 9 9 0 0118 0z"
          />
        </svg>
        <span>{{ successMessage }}</span>
      </div>

      <!-- Error message -->
      <div v-if="errorMessage" class="alert alert-error mb-4">
        <svg class="w-6 h-6" fill="none" stroke="currentColor" viewBox="0 0 24 24">
          <path
            stroke-linecap="round"
            stroke-linejoin="round"
            stroke-width="2"
            d="M12 8v4m0 4h.01M21 12a9 9 0 11-18 0 9 9 0 0118 0z"
          />
        </svg>
        <span>{{ errorMessage }}</span>
      </div>

      <!-- Theme grid -->
      <div class="space-y-8">
        <div v-for="group in themeGroups" :key="group.name" class="space-y-4">
          <!-- Group header -->
          <h3 class="text-lg font-semibold text-base-content/70"></h3>

          <!-- Group themes -->
          <div class="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5 gap-4">
            <button
              v-for="theme in group.themes"
              :key="theme.value"
              :disabled="loading"
              :class="[
                'relative p-4 rounded-lg border-2 transition-all duration-200',
                'hover:scale-105 hover:shadow-lg',
                'disabled:opacity-50 disabled:cursor-not-allowed',
                currentTheme === theme.value
                  ? 'border-primary bg-primary/10'
                  : 'border-base-300 hover:border-primary/50',
              ]"
              :data-theme="resolveTheme(theme.value)"
              @click="selectTheme(theme.value)"
            >
              <!-- Theme preview colors -->
              <div class="flex flex-col gap-2 mb-2">
                <div class="flex gap-1 h-8">
                  <div class="flex-1 rounded bg-primary"></div>
                  <div class="flex-1 rounded bg-secondary"></div>
                  <div class="flex-1 rounded bg-accent"></div>
                </div>
                <div class="h-4 rounded bg-base-content/10"></div>
              </div>

              <!-- Theme name -->
              <div class="text-sm font-medium text-center capitalize">
                {{ theme.label }}
              </div>

              <!-- Selected indicator -->
              <div
                v-if="currentTheme === theme.value"
                class="absolute top-2 right-2 w-6 h-6 bg-primary rounded-full flex items-center justify-center"
              >
                <svg
                  class="w-4 h-4 text-primary-content"
                  fill="none"
                  stroke="currentColor"
                  viewBox="0 0 24 24"
                >
                  <path
                    stroke-linecap="round"
                    stroke-linejoin="round"
                    stroke-width="3"
                    d="M5 13l4 4L19 7"
                  />
                </svg>
              </div>

              <!-- Loading spinner -->
              <div
                v-if="loading && selectedTheme === theme.value"
                class="absolute inset-0 bg-base-100/80 rounded-lg flex items-center justify-center"
              >
                <span class="loading loading-spinner loading-md text-primary"></span>
              </div>
            </button>
          </div>
        </div>
      </div>

      <div class="form-control mt-6">
        <label class="label cursor-pointer justify-start gap-4" for="theme-motion">
          <input
            id="theme-motion"
            type="checkbox"
            class="toggle"
            :checked="motionOn"
            @change="toggleMotion"
          />
          <span class="label-text">
            Background animation
            <span class="block text-xs text-base-content/70">
              Moving lights and current in themes that have them. Kept on this device; your device's
              reduced-motion setting always turns it off.
            </span>
          </span>
        </label>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { ref, computed, onMounted } from 'vue'
import { useAuthStore } from '@/stores/auth'
import { useConfigStore } from '@/stores/config'
import { themeGroups as groupThemes } from '@/themes/registry'
import { apiClient } from '@/utils/api'
import { motionSwitchedOn, setMotion } from '@/utils/motion'
import { resolveTheme, SYSTEM_THEME } from '@/utils/theme'
import type { User } from '@/types'

interface Props {
  userId?: string
}

const props = withDefaults(defineProps<Props>(), {
  userId: '',
})

const authStore = useAuthStore()
const configStore = useConfigStore()
const loading = ref(false)
const successMessage = ref('')
const errorMessage = ref('')
const selectedTheme = ref<string | null>(null)

// Get the user ID (either from props or current user)
const effectiveUserId = computed(() => props.userId || authStore.user?.id || '')

// The theme showing: the member's own choice, else the space's default, else
// "system" (matches how App.vue resolves the theme for display).
const currentTheme = computed(() => {
  const stored = authStore.user?.meta?.theme
  if (typeof stored === 'string' && stored) return stored
  return configStore.defaultTheme() || SYSTEM_THEME
})

// The registry is the list (#305): adding a theme there adds it here.
const themeGroups = computed(() => groupThemes())

// Decorative motion, per device (utils/motion.ts).
const motionOn = ref(motionSwitchedOn())
function toggleMotion() {
  motionOn.value = !motionOn.value
  setMotion(motionOn.value)
}

async function selectTheme(theme: string) {
  if (loading.value || theme === currentTheme.value) return

  loading.value = true
  selectedTheme.value = theme
  successMessage.value = ''
  errorMessage.value = ''

  try {
    const response = await apiClient.patch<User>(`/users/${effectiveUserId.value}/theme`, {
      theme,
    })

    if (response.success) {
      // Update the user in the auth store with the new data
      if (response.data) {
        authStore.user = response.data
      }

      // Apply the theme immediately
      document.documentElement.setAttribute(
        'data-theme',
        resolveTheme(theme, configStore.defaultTheme())
      )

      successMessage.value = `Theme changed to ${theme}`

      // Clear success message after 3 seconds
      setTimeout(() => {
        successMessage.value = ''
      }, 3000)
    }
  } catch (error: any) {
    console.error('Failed to update theme:', error)
    errorMessage.value = error.message || 'Failed to update theme. Please try again.'

    // Clear error message after 5 seconds
    setTimeout(() => {
      errorMessage.value = ''
    }, 5000)
  } finally {
    loading.value = false
    selectedTheme.value = null
  }
}

// Apply current theme on mount
onMounted(() => {
  document.documentElement.setAttribute(
    'data-theme',
    resolveTheme(currentTheme.value, configStore.defaultTheme())
  )
})
</script>
