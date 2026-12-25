<template>
  <ModalShell title="Edit Training Step" @close="$emit('close')">
    <form @submit.prevent="updateStep">
      <div class="form-group">
        <label for="step_number">Step Number:</label>
        <input
          id="step_number"
          v-model.number="form.step_number"
          type="number"
          class="input input-bordered input-sm w-full"
          min="1"
          required
        />
      </div>

      <div class="form-group">
        <label for="step_name">Title:</label>
        <input
          id="step_name"
          v-model="form.step_name"
          type="text"
          class="input input-bordered input-sm w-full"
          required
          placeholder="e.g., Safety Orientation"
        />
      </div>

      <div class="form-group">
        <label for="description">Description:</label>
        <textarea
          id="description"
          v-model="form.description"
          class="textarea textarea-bordered w-full"
          rows="3"
          required
          placeholder="Detailed description of the training step..."
        ></textarea>
      </div>

      <div class="form-group">
        <label for="assessment_type">Assessment Type:</label>
        <select
          id="assessment_type"
          v-model="form.assessment_type"
          class="select select-bordered select-sm w-full"
          required
        >
          <option value="practical">Practical Assessment</option>
          <option value="written">Written Test</option>
          <option value="both">Practical + Written</option>
          <option value="observation_only">Observation Only</option>
        </select>
      </div>

      <div v-if="form.assessment_type !== 'observation_only'" class="form-group">
        <label for="passing_score">Passing Score (%):</label>
        <input
          id="passing_score"
          v-model.number="form.passing_score"
          type="number"
          class="input input-bordered input-sm w-full"
          min="0"
          max="100"
          placeholder="e.g., 80"
        />
      </div>

      <div class="form-group">
        <label for="expires_after_days">Expires After (days):</label>
        <input
          id="expires_after_days"
          v-model.number="form.expires_after_days"
          type="number"
          class="input input-bordered input-sm w-full"
          min="1"
          placeholder="Leave blank for no expiration"
        />
      </div>

      <div class="form-group">
        <label for="training_materials_url">Safety Documentation:</label>
        <input
          id="training_materials_url"
          v-model="form.training_materials_url"
          type="text"
          class="input input-bordered input-sm w-full"
          placeholder="/wiki/safety/lathe or https://example.org/manual.pdf"
        />
        <small class="field-hint"
          >A page on this site, or an external link. Shown to members on the step.</small
        >
      </div>

      <div class="form-group">
        <label class="checkbox-label">
          <input
            id="self_attestable"
            v-model="form.self_attestable"
            type="checkbox"
            class="checkbox checkbox-sm"
            :disabled="assessmentBlocksSelfService"
          />
          <span class="checkbox-text">Self-service (members confirm this themselves)</span>
        </label>
        <small v-if="assessmentBlocksSelfService" class="field-hint"
          >Unavailable: this step requires an assessment, so somebody else has to judge it.</small
        >
        <small v-else class="field-hint"
          >Records the confirmation in the member's own name. For reading documentation, not for
          anything a trainer has to judge.</small
        >
      </div>

      <div class="form-group">
        <label class="checkbox-label">
          <input
            id="is_active"
            v-model="form.is_active"
            type="checkbox"
            class="checkbox checkbox-sm"
          />
          <span class="checkbox-text">Active (visible to users)</span>
        </label>
      </div>

      <div class="form-actions">
        <button type="button" :disabled="loading" class="btn btn-error" @click="deleteStep">
          {{ loading ? 'Deleting...' : 'Delete Step' }}
        </button>
        <button type="button" class="btn btn-ghost" @click="$emit('close')">Cancel</button>
        <button type="submit" :disabled="loading" class="btn btn-primary">
          {{ loading ? 'Updating...' : 'Update Training Step' }}
        </button>
      </div>
    </form>

    <div v-if="error" class="error-message alert alert-error mt-4" role="alert">
      {{ error }}
    </div>
  </ModalShell>
</template>

<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'
import { trainingApi } from '../utils/api'
import { AssessmentType, Tool, TrainingStep, UpdateTrainingStepRequest } from '../types'
import { materialsUrlError } from '@/lib/trainingMaterials'
import ModalShell from './ModalShell.vue'

interface Props {
  step: TrainingStep | null
  tool: Tool
  existingSteps: TrainingStep[]
}

const props = defineProps<Props>()

const emit = defineEmits<{
  close: []
  'step-updated': [step: TrainingStep]
  'step-deleted': [stepId: string]
}>()

// State
const loading = ref(false)
const error = ref('')

const form = reactive<UpdateTrainingStepRequest>({
  step_number: 1,
  step_name: '',
  description: '',
  training_materials_url: '',
  assessment_type: AssessmentType.Practical,
  passing_score: undefined,
  expires_after_days: undefined,
  is_active: true,
  self_attestable: false,
})

// Read from the stored step, not the form: this form has never sent
// `requires_assessment` and still does not, so its value is whatever the server
// holds. Greying the box out is a courtesy -- the server refuses the pairing on
// its own, and is the only thing that can, since a form that cannot set the
// field cannot be trusted to know it.
const assessmentBlocksSelfService = computed(() => props.step?.requires_assessment === true)

// Methods
const populateForm = (step: TrainingStep) => {
  form.step_number = step.step_number
  form.step_name = step.step_name
  form.description = step.description
  form.training_materials_url = step.training_materials_url ?? ''
  form.assessment_type = step.assessment_type
  form.passing_score = step.passing_score
  form.expires_after_days = step.expires_after_days
  form.is_active = step.is_active
  form.self_attestable = step.self_attestable ?? false
}

const updateStep = async () => {
  if (!props.step) return

  const badUrl = materialsUrlError(form.training_materials_url)
  if (badUrl) {
    error.value = badUrl
    return
  }

  try {
    loading.value = true
    error.value = ''

    const response = await trainingApi.updateTrainingStep(props.step.id, form)

    if (response.success && response.data) {
      emit('step-updated', response.data)
      emit('close')
    } else {
      error.value = response.error || 'Failed to update training step'
    }
  } catch (err: any) {
    error.value = err.message || 'Failed to update training step'
  } finally {
    loading.value = false
  }
}

const deleteStep = async () => {
  if (
    !props.step ||
    !confirm('Are you sure you want to delete this training step? This action cannot be undone.')
  ) {
    return
  }

  try {
    loading.value = true
    error.value = ''

    const response = await trainingApi.deleteTrainingStep(props.step.id)

    if (response.success) {
      emit('step-deleted', props.step.id)
      emit('close')
    } else {
      error.value = response.error || 'Failed to delete training step'
    }
  } catch (err: any) {
    error.value = err.message || 'Failed to delete training step'
  } finally {
    loading.value = false
  }
}

// Watch for changes to the step prop
watch(
  () => props.step,
  (newStep) => {
    if (newStep) {
      populateForm(newStep)
    }
  },
  { immediate: true }
)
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
