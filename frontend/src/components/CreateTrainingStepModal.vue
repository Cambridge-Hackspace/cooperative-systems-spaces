<template>
  <ModalShell title="Create Training Step" @close="$emit('close')">
    <form @submit.prevent="createStep">
      <div class="form-group">
        <label for="tool_id">Tool:</label>
        <select
          id="tool_id"
          v-model="form.tool_id"
          class="select select-bordered select-sm w-full"
          required
        >
          <option value="">Select a tool</option>
          <option :value="SPACE">The space (onboarding)</option>
          <option v-for="tool in tools" :key="tool.id" :value="tool.id">
            {{ tool.name }}
          </option>
        </select>
      </div>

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
        <label for="step_kind">Completed by:</label>
        <select id="step_kind" v-model="form.kind" class="select select-bordered select-sm w-full">
          <option value="standard">A trainer, or the member confirming it</option>
          <option value="signature">Signing documents on the page</option>
        </select>
      </div>

      <div v-if="form.kind === 'signature'" class="form-group">
        <label for="signature_methods">Signed by:</label>
        <select
          id="signature_methods"
          v-model="form.signature_methods"
          class="select select-bordered select-sm w-full"
        >
          <option value="either">Typing a name or drawing</option>
          <option value="typed">Typing a name only</option>
          <option value="drawn">Drawing only</option>
        </select>
        <small class="field-hint"
          >Pick the documents from the step's Documents button once it is made.</small
        >
      </div>

      <div v-if="form.kind !== 'signature'" class="form-group">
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

      <div
        v-if="form.kind !== 'signature' && form.assessment_type !== 'observation_only'"
        class="form-group"
      >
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

      <div v-if="form.kind !== 'signature'" class="form-group">
        <label class="checkbox-label">
          <input
            id="self_attestable"
            v-model="form.self_attestable"
            type="checkbox"
            class="checkbox checkbox-sm"
          />
          <span class="checkbox-text px-4">Self-service (members confirm this themselves)</span>
        </label>
        <small class="field-hint"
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
          <span class="checkbox-text px-4">Active (visible to users)</span>
        </label>
      </div>

      <div class="form-actions">
        <button type="button" class="btn btn-ghost" @click="$emit('close')">Cancel</button>
        <button type="submit" :disabled="loading" class="btn btn-primary">
          {{ loading ? 'Creating...' : 'Create Training Step' }}
        </button>
      </div>
    </form>

    <div v-if="error" class="error-message alert alert-error mt-4" role="alert">
      {{ error }}
    </div>
  </ModalShell>
</template>

<script setup lang="ts">
import { ref, reactive } from 'vue'
import { trainingApi } from '../utils/api'
import { Tool, CreateTrainingStepRequest, TrainingStep, AssessmentType } from '../types'
import { materialsUrlError } from '@/lib/trainingMaterials'
import ModalShell from './ModalShell.vue'

interface Props {
  tools: Tool[]
}
defineProps<Props>()
const emit = defineEmits<{
  close: []
  created: [step: TrainingStep]
}>()

// The select's value for the space's own course, which has no tool.
const SPACE = '__space__'

// State
const loading = ref(false)
const error = ref('')

const form = reactive<CreateTrainingStepRequest>({
  tool_id: '',
  step_number: 1,
  step_name: '',
  description: '',
  training_materials_url: '',
  assessment_type: AssessmentType.Practical,
  passing_score: undefined,
  expires_after_days: undefined,
  is_active: true,
  self_attestable: false,
  kind: 'standard',
  signature_methods: 'either',
})

// Methods
const createStep = async () => {
  const badUrl = materialsUrlError(form.training_materials_url)
  if (badUrl) {
    error.value = badUrl
    return
  }

  try {
    loading.value = true
    error.value = ''

    const { tool_id, ...all } = form
    // A signing step is completed by signing alone: never self-service.
    const rest =
      all.kind === 'signature'
        ? { ...all, self_attestable: false }
        : { ...all, kind: 'standard' as const }
    const request: CreateTrainingStepRequest =
      tool_id === SPACE ? { ...rest, course: 'space' } : { ...rest, tool_id, course: 'tool' }
    const response = await trainingApi.createTrainingStep(request)

    if (response.success && response.data) {
      emit('created', response.data)
    } else {
      error.value = response.error || 'Failed to create training step'
    }
  } catch (err: any) {
    error.value = err.message || 'Failed to create training step'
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
