<template>
  <div
    class="modal-overlay scrim fixed inset-0 z-[1000] flex items-center justify-center"
    @click="emit('close')"
  >
    <div
      class="modal-content bg-base-100 text-base-content rounded-box shadow-xl w-[95%] sm:w-[90%] max-h-[90vh] overflow-y-auto"
      :class="WIDTHS[size]"
      role="dialog"
      aria-modal="true"
      :aria-labelledby="titleId"
      @click.stop
    >
      <div class="modal-header flex items-start justify-between gap-4 p-6 border-b border-base-300">
        <div>
          <h3 :id="titleId" class="m-0 text-xl font-bold">{{ title }}</h3>
          <p v-if="subtitle" class="subtitle m-0 mt-1 text-sm text-base-content/70">
            {{ subtitle }}
          </p>
        </div>
        <button
          type="button"
          class="close-btn btn btn-ghost btn-sm btn-square text-xl text-base-content/70 hover:text-base-content"
          aria-label="Close"
          @click="emit('close')"
        >
          &times;
        </button>
      </div>

      <div class="modal-body p-6">
        <slot />
      </div>

      <div
        v-if="$slots.footer"
        class="modal-footer flex justify-end gap-4 px-6 py-4 border-t border-base-300 bg-base-200"
      >
        <slot name="footer" />
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
// The frame every page-owned modal shares: a scrim that closes on a click
// outside, a panel on the theme's base colours, a titled header with a close
// button, a body, and a footer for whoever passes one. The modals bring only
// what is theirs to say, so the theme -- not each modal -- decides what a
// modal looks like (#305).
import { useId } from 'vue'

// Whole class names, so Tailwind's scan finds each one.
const WIDTHS = {
  sm: 'max-w-[500px]',
  md: 'max-w-[600px]',
  lg: 'max-w-[800px]',
} as const

withDefaults(
  defineProps<{
    title: string
    subtitle?: string
    size?: keyof typeof WIDTHS
  }>(),
  { subtitle: undefined, size: 'md' }
)

const emit = defineEmits<{ close: [] }>()

const titleId = useId()
</script>
