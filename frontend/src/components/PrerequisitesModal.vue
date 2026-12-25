<template>
  <ModalShell
    title="Manage Prerequisites"
    :subtitle="step?.step_name"
    size="lg"
    @close="$emit('close')"
  >
    <!-- Current Prerequisites -->
    <div class="section">
      <h4>Current Prerequisites</h4>
      <div
        v-if="prerequisites.length === 0"
        class="empty-state bg-base-200 rounded-box p-4 text-center italic text-base-content/70"
      >
        No prerequisites defined for this training step.
      </div>
      <div v-else class="prerequisites-list">
        <div
          v-for="prereq in prerequisites"
          :key="prereq.id"
          class="prerequisite-item border border-base-300 rounded-box"
        >
          <div class="prerequisite-info">
            <strong>Step {{ prereq.step_number }}: {{ prereq.step_name }}</strong>
            <p class="prerequisite-description m-0 text-sm text-base-content/70">
              {{ prereq.description }}
            </p>
          </div>
          <button
            class="btn btn-error btn-sm"
            :disabled="loading"
            @click="removePrerequisite(prereq.id)"
          >
            Remove
          </button>
        </div>
      </div>
    </div>

    <!-- Add New Prerequisite -->
    <div class="section">
      <h4>Add Prerequisite</h4>
      <form class="add-form" @submit.prevent="addPrerequisite">
        <div class="form-group">
          <label for="prerequisite">Select Training Step:</label>
          <select
            id="prerequisite"
            v-model="selectedPrerequisite"
            class="select select-bordered select-sm w-full"
            required
          >
            <option value="">Choose a training step</option>
            <option
              v-for="availableStep in availableSteps"
              :key="availableStep.id"
              :value="availableStep.id"
            >
              {{ getToolName(availableStep.tool_id) }} - Step {{ availableStep.step_number }}:
              {{ availableStep.step_name }}
            </option>
          </select>
        </div>
        <button
          type="submit"
          class="btn btn-primary btn-sm"
          :disabled="loading || !selectedPrerequisite"
        >
          {{ loading ? 'Adding...' : 'Add Prerequisite' }}
        </button>
      </form>
    </div>

    <!-- Training Flow Visualization -->
    <div class="section">
      <h4>Training Flow</h4>
      <div class="flow-visualization bg-base-200 rounded-box">
        <div v-if="prerequisites.length === 0" class="flow-item current">
          <div class="flow-step border-2 border-success bg-success/10">
            {{ step?.step_name }}
          </div>
        </div>
        <template v-else>
          <div v-for="(prereq, index) in sortedPrerequisites" :key="prereq.id" class="flow-item">
            <div class="flow-step prerequisite border-2 border-info bg-info/10">
              Step {{ prereq.step_number }}: {{ prereq.step_name }}
            </div>
            <div
              v-if="index < sortedPrerequisites.length - 1 || step"
              class="flow-arrow text-base-content/70"
            >
              ↓
            </div>
          </div>
          <div v-if="step" class="flow-item current">
            <div class="flow-step border-2 border-success bg-success/10">
              Step {{ step.step_number }}: {{ step.step_name }}
            </div>
          </div>
        </template>
      </div>
    </div>

    <div v-if="error" class="error-message alert alert-error mt-4" role="alert">
      {{ error }}
    </div>

    <div class="modal-footer border-t border-base-300">
      <button type="button" class="btn btn-ghost" @click="$emit('close')">Close</button>
    </div>
  </ModalShell>
</template>

<script setup lang="ts">
import { ref, computed, onMounted, watch } from 'vue'
import { trainingApi } from '../utils/api'
import type { TrainingStep } from '../types'
import ModalShell from './ModalShell.vue'

interface Props {
  step: TrainingStep | null
  allSteps: TrainingStep[]
}

const props = defineProps<Props>()

const emit = defineEmits<{
  close: []
  updated: []
}>()

const loading = ref(false)
const error = ref('')
const prerequisites = ref<TrainingStep[]>([])
const selectedPrerequisite = ref('')

const availableSteps = computed(() => {
  if (!props.step) return []

  // Filter out the current step and steps that are already prerequisites
  const existingPrereqIds = prerequisites.value.map((p) => p.id)
  return props.allSteps.filter(
    (step) => step.id !== props.step?.id && !existingPrereqIds.includes(step.id)
  )
})

const sortedPrerequisites = computed(() => {
  return [...prerequisites.value].sort((a, b) => a.step_number - b.step_number)
})

const loadPrerequisites = async () => {
  if (!props.step) return

  try {
    loading.value = true
    const response = await trainingApi.getTrainingPrerequisites(props.step.id)
    if (response.success && response.data) {
      prerequisites.value = response.data
    }
  } catch (err: any) {
    error.value = err.message || 'Failed to load prerequisites'
  } finally {
    loading.value = false
  }
}

const addPrerequisite = async () => {
  if (!props.step || !selectedPrerequisite.value) return

  loading.value = true
  try {
    const response = await trainingApi.addTrainingPrerequisite({
      training_step_id: props.step.id,
      prerequisite_step_id: selectedPrerequisite.value,
    })

    if (response.success) {
      await loadPrerequisites()
      selectedPrerequisite.value = ''
      emit('updated')
    } else {
      error.value = response.error || 'Failed to add prerequisite'
    }
  } catch (err: any) {
    error.value = err.message || 'Failed to add prerequisite'
  } finally {
    loading.value = false
  }
}

const removePrerequisite = async (prerequisiteId: string) => {
  if (!confirm('Are you sure you want to remove this prerequisite?')) return

  loading.value = true
  try {
    const response = await trainingApi.removeTrainingPrerequisite(prerequisiteId)

    if (response.success) {
      await loadPrerequisites()
      emit('updated')
    } else {
      error.value = response.error || 'Failed to remove prerequisite'
    }
  } catch (err: any) {
    error.value = err.message || 'Failed to remove prerequisite'
  } finally {
    loading.value = false
  }
}

const getToolName = (toolId: string): string => {
  // This would ideally come from a tools lookup, but for now we'll use the tool_id
  // In a real implementation, you might pass tools as a prop or fetch them
  return `Tool ${toolId.slice(0, 8)}...`
}

watch(
  () => props.step,
  (newStep) => {
    if (newStep) {
      void loadPrerequisites()
    }
  },
  { immediate: true }
)

onMounted(() => {
  if (props.step) {
    void loadPrerequisites()
  }
})
</script>

<style scoped>
.section {
  margin-bottom: 2rem;
}

.section h4 {
  margin-bottom: 1rem;
  font-weight: 600;
}

.prerequisites-list {
  display: flex;
  flex-direction: column;
  gap: 0.5rem;
}

.prerequisite-item {
  display: flex;
  justify-content: space-between;
  align-items: center;
  padding: 1rem;
}

.prerequisite-info {
  flex-grow: 1;
}

.prerequisite-info strong {
  display: block;
  margin-bottom: 0.25rem;
}

.add-form {
  display: flex;
  gap: 1rem;
  align-items: end;
}

.form-group {
  flex-grow: 1;
}

.form-group label {
  display: block;
  margin-bottom: 0.5rem;
  font-weight: 500;
}

.flow-visualization {
  display: flex;
  flex-direction: column;
  align-items: center;
  padding: 1rem;
}

.flow-item {
  display: flex;
  flex-direction: column;
  align-items: center;
  margin: 0.5rem 0;
}

.flow-step {
  padding: 1rem 1.5rem;
  border-radius: 8px;
  text-align: center;
  font-weight: 500;
  max-width: 300px;
}

.flow-arrow {
  font-size: 1.5rem;
  margin: 0.5rem 0;
}

.modal-footer {
  display: flex;
  justify-content: flex-end;
  gap: 1rem;
  padding-top: 1rem;
  margin-top: 1rem;
}

@media (max-width: 768px) {
  .add-form {
    flex-direction: column;
    align-items: stretch;
  }

  .prerequisite-item {
    flex-direction: column;
    align-items: stretch;
    gap: 1rem;
  }
}
</style>
