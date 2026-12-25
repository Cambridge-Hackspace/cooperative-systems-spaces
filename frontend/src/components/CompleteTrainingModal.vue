<template>
  <ModalShell title="Complete Training Session" @close="$emit('close')">
    <div class="step-info bg-base-200 rounded-box p-4 mb-6">
      <h4 class="m-0 mb-2 font-semibold">{{ step.step_name }}</h4>
      <p class="m-0 mb-4 text-base-content/70">{{ step.description }}</p>
      <div class="trainee-info text-sm text-base-content/70">
        <strong>Trainee:</strong> {{ user.full_name }} ({{ user.username }})
      </div>
    </div>

    <form @submit.prevent="completeTraining">
      <div class="form-group">
        <label class="checkbox-label">
          <input v-model="form.passed" type="checkbox" class="checkbox checkbox-sm" />
          <span class="checkbox-text">Training completed successfully</span>
        </label>
      </div>

      <div v-if="step.passing_score" class="form-group">
        <label for="score">Assessment Score (%):</label>
        <input
          id="score"
          v-model.number="form.assessment_score"
          type="number"
          class="input input-bordered input-sm w-full"
          min="0"
          max="100"
          :placeholder="`Minimum passing score: ${step.passing_score}%`"
        />
        <div v-if="form.assessment_score && step.passing_score" class="score-feedback mt-2 text-sm">
          <span
            v-if="form.assessment_score >= step.passing_score"
            class="score-pass font-medium text-success"
          >
            ✓ Meets passing requirements
          </span>
          <span v-else class="score-fail font-medium text-error">
            ✗ Below passing score ({{ step.passing_score }}%)
          </span>
        </div>
      </div>

      <div class="form-group">
        <label for="notes">Training Notes:</label>
        <textarea
          id="notes"
          v-model="form.notes"
          class="textarea textarea-bordered w-full"
          rows="4"
          placeholder="Detailed notes about the training session, performance, areas for improvement, etc..."
          required
        ></textarea>
      </div>

      <div
        v-if="form.passed"
        class="training-summary rounded-box border border-success/40 bg-success/10 p-4 my-4"
      >
        <h5 class="m-0 mb-2 font-semibold">Training Completion Summary</h5>
        <ul class="m-0 list-disc pl-6 space-y-1">
          <li>Trainee has successfully completed the training requirements</li>
          <li v-if="step.expires_after_days">
            Certification will expire in {{ step.expires_after_days }} days
          </li>
          <li v-if="form.assessment_score">Final score: {{ form.assessment_score }}%</li>
          <li>This will unlock access to the next training step (if applicable)</li>
        </ul>
      </div>

      <div
        v-else-if="form.passed === false"
        class="training-failed rounded-box border border-warning/40 bg-warning/10 p-4 my-4"
      >
        <h5 class="m-0 mb-2 font-semibold">Training Not Completed</h5>
        <p class="m-0">
          Please provide detailed notes about what needs improvement before the trainee can retry.
        </p>
      </div>

      <div class="form-actions">
        <button type="button" class="btn btn-ghost" @click="$emit('close')">Cancel</button>
        <button
          type="submit"
          :disabled="loading || !canSubmit"
          :class="form.passed ? 'btn btn-success' : 'btn btn-warning'"
        >
          {{ loading ? 'Saving...' : form.passed ? 'Mark Complete' : 'Mark Failed' }}
        </button>
      </div>
    </form>

    <div v-if="error" class="error-message alert alert-error mt-4" role="alert">
      {{ error }}
    </div>
  </ModalShell>
</template>

<script setup lang="ts">
import { ref, computed } from 'vue'
import { trainingApi } from '../utils/api'
import type { TrainingStep, CompleteTrainingRequest, User } from '../types'
import ModalShell from './ModalShell.vue'

interface Props {
  step: TrainingStep
  user: User
}

const props = defineProps<Props>()

const emit = defineEmits<{
  close: []
  completed: []
}>()

// State
const loading = ref(false)
const error = ref('')

const form = ref<CompleteTrainingRequest & { assessment_score?: number }>({
  training_step_id: props.step.id,
  passed: true,
  assessment_score: undefined,
  notes: '',
})

// Computed
const canSubmit = computed(() => {
  // Must have notes
  if (!form.value.notes.trim()) return false

  // If there's a passing score requirement and they passed, must meet minimum score
  if (props.step.passing_score && form.value.passed) {
    if (!form.value.assessment_score || form.value.assessment_score < props.step.passing_score) {
      return false
    }
  }

  return true
})

// Methods
const completeTraining = async () => {
  try {
    loading.value = true
    error.value = ''

    // Validate score requirements
    if (props.step.passing_score && form.value.passed) {
      if (!form.value.assessment_score || form.value.assessment_score < props.step.passing_score) {
        form.value.passed = false
      }
    }

    const requestData: CompleteTrainingRequest = {
      training_step_id: form.value.training_step_id,
      passed: form.value.passed,
      assessment_score: form.value.assessment_score,
      notes: form.value.notes,
    }

    const response = await trainingApi.completeTrainingSession(props.user.id, requestData)

    if (response.success) {
      emit('completed')
    } else {
      error.value = response.error || 'Failed to complete training session'
    }
  } catch (err: any) {
    error.value = err.message || 'Failed to complete training session'
  } finally {
    loading.value = false
  }
}
</script>

<style scoped>
.form-group {
  margin-bottom: 1rem;
}

.form-group label {
  display: block;
  margin-bottom: 0.5rem;
  font-weight: 500;
}

.form-group .checkbox-label {
  display: flex;
  align-items: center;
  gap: 0.5rem;
  cursor: pointer;
  font-weight: normal;
}

.form-actions {
  display: flex;
  gap: 1rem;
  justify-content: flex-end;
  margin-top: 1.5rem;
}

@media (max-width: 768px) {
  .form-actions {
    flex-direction: column;
  }
}
</style>
