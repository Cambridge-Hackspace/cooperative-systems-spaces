<template>
  <div
    class="tool-card card h-full border-l-4 bg-base-200 shadow-sm transition-shadow hover:shadow-md"
    :class="[`status-${tool.status}`, tone.border]"
  >
    <!--
      Built from the theme's components (#305): a tool's status is a meaning
      (success, warning, info, error...), and each theme decides what that
      looks like. The status-* classes stay as hooks for tests and themes.
    -->
    <div class="card-body gap-4 p-6">
      <div class="tool-header flex items-start justify-between gap-2">
        <div class="tool-title text-base-content">
          <h3 class="text-lg font-bold leading-tight">{{ tool.name }}</h3>
          <span class="tool-category text-xs font-semibold uppercase text-secondary">
            {{ formatCategory(tool.category) }}
          </span>
        </div>
        <div class="tool-status">
          <span
            class="status-badge badge font-semibold uppercase"
            :class="[`status-${tool.status}`, tone.badge]"
          >
            {{ formatStatus(tool.status) }}
          </span>
        </div>
      </div>

      <div class="tool-info flex-1 space-y-2 text-sm leading-snug">
        <div v-if="tool.description" class="info-row">
          <strong class="text-base-content">Description:</strong> {{ tool.description }}
        </div>
        <div v-if="tool.location" class="info-row">
          <strong class="text-base-content">Location:</strong> {{ tool.location }}
        </div>
        <div v-if="tool.serial_number" class="info-row">
          <strong class="text-base-content">Serial #:</strong> {{ tool.serial_number }}
        </div>
        <div v-if="tool.purchase_date" class="info-row">
          <strong class="text-base-content">Purchased:</strong> {{ formatDate(tool.purchase_date) }}
        </div>
        <div v-if="tool.purchase_price" class="info-row">
          <strong class="text-base-content">Price:</strong> ${{ tool.purchase_price }}
        </div>
      </div>

      <div v-if="canManage" class="tool-actions mt-auto space-y-2 border-t border-base-300 pt-4">
        <div class="status-controls flex items-center gap-2">
          <select
            :value="selectedStatus ?? tool.status"
            class="status-select select select-bordered select-sm flex-1"
            @change="onStatusChange"
          >
            <option value="idle">Idle</option>
            <option value="in_use">In Use</option>
            <option value="maintenance">Maintenance</option>
            <option value="broken">Broken</option>
            <option value="repair">Repair</option>
            <option value="retired">Retired</option>
          </select>
          <button v-if="selectedStatus" class="btn btn-sm btn-primary" @click="confirmStatusChange">
            Update
          </button>
        </div>

        <textarea
          v-if="selectedStatus"
          v-model="statusChangeNotes"
          placeholder="Notes for status change..."
          class="notes-input textarea textarea-bordered w-full text-sm"
          rows="2"
        ></textarea>

        <div class="action-buttons flex flex-wrap gap-2">
          <button class="btn btn-sm btn-secondary" @click="$emit('edit', tool)">Edit</button>
          <button class="btn btn-sm btn-info" @click="$emit('view-history', tool)">History</button>
          <button v-if="hasTrainingSteps" class="btn btn-sm btn-info" @click="showTraining">
            <span class="training-icon">🎓</span>
            Manage Training
          </button>
          <button v-else class="btn btn-sm btn-primary" @click="showSetupTraining">
            <span class="training-icon">🎓</span>
            Set Up Training
          </button>
          <button
            class="btn btn-sm btn-error"
            :disabled="tool.status === 'in_use'"
            @click="$emit('delete', tool)"
          >
            Delete
          </button>
        </div>
      </div>

      <div v-else class="member-actions mt-auto space-y-2 border-t border-base-300 pt-4">
        <div class="availability-info">
          <div
            v-if="tool.status === 'idle'"
            class="available alert alert-success justify-center py-2 font-semibold"
          >
            ✅ Available for use
          </div>
          <div
            v-else-if="tool.status === 'in_use'"
            class="in-use alert alert-warning justify-center py-2 font-semibold"
          >
            ⏳ Currently in use
          </div>
          <div v-else class="unavailable alert alert-error justify-center py-2 font-semibold">
            ❌ Not available ({{ formatStatus(tool.status) }})
          </div>
        </div>
        <!-- Training Button -->
        <button
          v-if="hasTrainingSteps"
          class="btn btn-info training-btn w-full"
          @click="showTraining"
        >
          <span class="training-icon">🎓</span>
          View Training
        </button>

        <!--
          `v-if`, not `v-else-if`. This was chained onto the button above, whose
          condition is `hasTrainingSteps` -- so the else branch only ran when
          there were no training steps, while its own condition required there to
          be some. The two are mutually exclusive, and this warning could
          therefore never render: nobody was ever told that training is required
          before using a tool.

          They are also not alternatives. A tool with training steps that the
          viewer has not completed should show both the button and the warning.
        -->
        <div
          v-if="tool.status === 'idle' && hasTrainingSteps && !canUseBasedOnTraining"
          class="training-warning alert alert-warning flex-col gap-1 text-center"
        >
          <p class="font-semibold">⚠️ Training required before using this tool</p>
          <small class="text-xs">Click "View Training" to see requirements</small>
        </div>
      </div>
    </div>

    <!-- Training Modal -->
    <ToolTrainingModal
      v-if="showTrainingModal"
      :tool="tool"
      @close="showTrainingModal = false"
      @training-updated="onTrainingUpdated"
      @training-status-changed="onTrainingStatusChanged"
    />
  </div>
</template>

<script setup lang="ts">
import { computed, ref } from 'vue'
import type { Tool, ToolStatus } from '../types/tools'
import ToolTrainingModal from './ToolTrainingModal.vue'

interface Props {
  tool: Tool
  canManage: boolean
  canUseBasedOnTraining?: boolean
  hasTrainingSteps?: boolean
}

interface Emits {
  (e: 'edit', tool: Tool): void
  (e: 'delete', tool: Tool): void
  (e: 'status-change', tool: Tool, status: ToolStatus, notes?: string): void
  (e: 'view-history', tool: Tool): void
  (e: 'training-updated'): void
  (e: 'training-status-changed', toolId: string, canAccessTool: boolean): void
}

const props = withDefaults(defineProps<Props>(), {
  canUseBasedOnTraining: true,
  hasTrainingSteps: false,
})

const emit = defineEmits<Emits>()

/**
 * What each status means, as the theme's classes for that meaning (#305).
 * Whole class names, so Tailwind sees them in the source.
 */
const TONES: Record<string, { border: string; badge: string }> = {
  idle: { border: 'border-l-success', badge: 'badge-success' },
  in_use: { border: 'border-l-warning', badge: 'badge-warning' },
  maintenance: { border: 'border-l-info', badge: 'badge-info' },
  broken: { border: 'border-l-error', badge: 'badge-error' },
  repair: { border: 'border-l-accent', badge: 'badge-accent' },
  retired: { border: 'border-l-base-300', badge: 'badge-ghost' },
}
const tone = computed(
  () => TONES[props.tool.status] ?? { border: 'border-l-base-300', badge: 'badge-ghost' }
)

// State
const statusChangeNotes = ref<string | null>(null)
const selectedStatus = ref<ToolStatus | null>(null)
const showTrainingModal = ref(false)

// Methods
const onStatusChange = (event: Event) => {
  const target = event.target as HTMLSelectElement
  const newStatus = target.value as ToolStatus

  if (newStatus !== props.tool.status) {
    statusChangeNotes.value = ''
    selectedStatus.value = newStatus // Store the selected status
  }
}

const confirmStatusChange = () => {
  if (selectedStatus.value) {
    emit('status-change', props.tool, selectedStatus.value, statusChangeNotes.value || undefined)
    statusChangeNotes.value = null
    selectedStatus.value = null
  }
}

const formatCategory = (category: string) => {
  return category.replace(/_/g, ' ').replace(/\b\w/g, (l) => l.toUpperCase())
}

const formatStatus = (status: string) => {
  return status.replace(/_/g, ' ').replace(/\b\w/g, (l) => l.toUpperCase())
}

const formatDate = (dateString: string) => {
  return new Date(dateString).toLocaleDateString()
}

const showTraining = () => {
  showTrainingModal.value = true
}

const showSetupTraining = () => {
  // For now, just show the training modal which handles both cases
  showTrainingModal.value = true
}

const onTrainingUpdated = () => {
  emit('training-updated')
}

const onTrainingStatusChanged = (toolId: string, canAccessTool: boolean) => {
  emit('training-status-changed', toolId, canAccessTool)
}
</script>
