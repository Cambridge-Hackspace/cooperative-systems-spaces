<template>
  <div class="modal-overlay" @click="$emit('close')">
    <div class="modal-content bg-base-100" @click.stop>
      <div class="modal-header bg-gradient-to-br from-primary via-secondary to-primary">
        <h3 class="font-bold">Create Training Step</h3>
        <button class="close-btn" @click="$emit('close')">&times;</button>
      </div>

      <div class="modal-body bg-base-200">
        <form @submit.prevent="createStep">
          <div class="form-group">
            <label for="tool_id">Tool:</label>
            <select id="tool_id" v-model="form.tool_id" class="form-control select" required>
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
              class="form-control input"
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
              class="form-control input"
              required
              placeholder="e.g., Safety Orientation"
            />
          </div>

          <div class="form-group">
            <label for="description">Description:</label>
            <textarea
              id="description"
              v-model="form.description"
              class="form-control textarea"
              rows="3"
              required
              placeholder="Detailed description of the training step..."
            ></textarea>
          </div>

          <div class="form-group">
            <label for="step_kind">Completed by:</label>
            <select id="step_kind" v-model="form.kind" class="form-control select">
              <option value="standard">A trainer, or the member confirming it</option>
              <option value="signature">Signing documents on the page</option>
            </select>
          </div>

          <div v-if="form.kind === 'signature'" class="form-group">
            <label for="signature_methods">Signed by:</label>
            <select
              id="signature_methods"
              v-model="form.signature_methods"
              class="form-control select"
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
              class="form-control select"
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
              class="form-control input"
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
              class="form-control input"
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
              class="form-control input"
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
                class="checkbox"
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
              <input id="is_active" v-model="form.is_active" type="checkbox" class="checkbox" />
              <span class="checkbox-text px-4">Active (visible to users)</span>
            </label>
          </div>

          <div class="form-actions">
            <button type="button" class="btn btn-secondary" @click="$emit('close')">Cancel</button>
            <button type="submit" :disabled="loading" class="btn btn-primary">
              {{ loading ? 'Creating...' : 'Create Training Step' }}
            </button>
          </div>
        </form>

        <div v-if="error" class="error-message">
          {{ error }}
        </div>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { ref, reactive } from 'vue'
import { trainingApi } from '../utils/api'
import { Tool, CreateTrainingStepRequest, TrainingStep, AssessmentType } from '../types'
import { materialsUrlError } from '@/lib/trainingMaterials'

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
.modal-overlay {
  position: fixed;
  top: 0;
  left: 0;
  right: 0;
  bottom: 0;
  background: rgba(0, 0, 0, 0.5);
  display: flex;
  align-items: center;
  justify-content: center;
  z-index: 1000;
}

.modal-content {
  background: var(--fallback-b1, oklch(var(--b1) / 1));
  border-radius: 8px;
  max-width: 600px;
  width: 90%;
  max-height: 90vh;
  overflow-y: auto;
}

.modal-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
  padding: 1.5rem;
  border-bottom: 1px solid var(--fallback-b3, oklch(var(--b3) / 1));
}

.modal-header h3 {
  margin: 0;
  font-size: 1.5rem;
}

.close-btn {
  background: none;
  border: none;
  font-size: 1.5rem;
  cursor: pointer;
  color: #6c757d;
  padding: 0;
  width: 30px;
  height: 30px;
  display: flex;
  align-items: center;
  justify-content: center;
}

.close-btn:hover {
  color: var(--fallback-bc, oklch(var(--bc) / 1));
}

.modal-body {
  padding: 1.5rem;
}

.form-group {
  margin-bottom: 1rem;
}

.form-group label {
  display: block;
  margin-bottom: 0.5rem;
  font-weight: 500;
}

.checkbox-label {
  display: flex;
  align-items: center;
  gap: 0.5rem;
  cursor: pointer;
  font-weight: normal;
}

.checkbox {
  width: 18px;
  height: 18px;
}

.checkbox-text {
  //color: #2c3e50;
}

.form-control {
  width: 100%;
  padding: 0.5rem;
  border: 1px solid var(--fallback-b3, oklch(var(--b3) / 1));
  border-radius: 4px;
  font-size: 0.9rem;
}

.form-control:focus {
  outline: none;
  border-color: #007bff;
  box-shadow: 0 0 0 2px rgba(0, 123, 255, 0.25);
}

.form-actions {
  display: flex;
  gap: 1rem;
  justify-content: flex-end;
  margin-top: 1.5rem;
}

.btn {
  padding: 0.5rem 1rem;
  border: 1px solid transparent;
  border-radius: 4px;
  cursor: pointer;
  font-size: 0.9rem;
  transition: all 0.2s;
}

.btn:disabled {
  opacity: 0.6;
  cursor: not-allowed;
}

.error-message {
  background: #f8d7da;
  color: #721c24;
  padding: 0.75rem;
  border-radius: 4px;
  margin-top: 1rem;
  border: 1px solid #f5c6cb;
}

@media (max-width: 768px) {
  .modal-content {
    width: 95%;
    margin: 1rem;
  }

  .form-actions {
    flex-direction: column;
  }

  .btn {
    width: 100%;
  }
}
</style>
