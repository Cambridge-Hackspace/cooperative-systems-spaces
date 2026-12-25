<template>
  <ModalShell title="Start Training Session" size="sm" @close="$emit('close')">
    <div class="step-info bg-base-200 rounded-box p-4 mb-6">
      <h4 class="m-0 mb-2 font-semibold">{{ step.step_name }}</h4>
      <p class="m-0 mb-4 text-base-content/70">{{ step.description }}</p>
      <div class="step-meta flex flex-col gap-1 text-sm text-base-content/70">
        <span class="assessment-type">
          Assessment Type: {{ formatAssessmentType(step.assessment_type) }}
        </span>
        <span v-if="step.passing_score" class="passing-score">
          Passing Score: {{ step.passing_score }}%
        </span>
      </div>
    </div>

    <form @submit.prevent="startTraining">
      <div class="form-group">
        <label for="instructor">Select Instructor (Optional):</label>
        <select
          id="instructor"
          v-model="form.instructor_id"
          class="select select-bordered select-sm w-full"
        >
          <option value="">Self-study (No instructor)</option>
          <option
            v-for="instructor in availableInstructors"
            :key="instructor.id"
            :value="instructor.id"
          >
            {{ instructor.full_name || instructor.username }}
          </option>
        </select>
      </div>

      <div class="form-group">
        <label for="notes">Notes (Optional):</label>
        <textarea
          id="notes"
          v-model="form.notes"
          class="textarea textarea-bordered w-full"
          rows="3"
          placeholder="Any additional notes about this training session..."
        ></textarea>
      </div>

      <div class="form-actions">
        <button type="button" class="btn btn-ghost" @click="$emit('close')">Cancel</button>
        <button type="submit" :disabled="loading" class="btn btn-primary">
          {{ loading ? 'Starting...' : 'Start Training' }}
        </button>
      </div>
    </form>

    <div v-if="error" class="error-message alert alert-error mt-4" role="alert">
      {{ error }}
    </div>
  </ModalShell>
</template>

<script setup lang="ts">
import { ref, onMounted } from 'vue'
import { trainingApi, userApi } from '../utils/api'
import type { TrainingStep, StartTrainingRequest, AssessmentType, User } from '../types'
import { useTiersStore } from '@/stores/tiers'
import ModalShell from './ModalShell.vue'

const tiersStore = useTiersStore()

interface Props {
  step: TrainingStep
  user: User
}

const props = defineProps<Props>()

const emit = defineEmits<{
  close: []
  started: []
}>()

// State
const loading = ref(false)
const error = ref('')
const availableInstructors = ref<User[]>([])

const form = ref<StartTrainingRequest>({
  training_step_id: props.step.id,
  instructor_id: undefined,
  notes: '',
})

// Methods
const loadInstructors = async () => {
  try {
    // In a real implementation, you'd have an endpoint to get certified instructors
    // For now, we'll get staff/admin users as potential instructors: those whose
    // tier carries staff access, whatever it is called (#301).
    const [response] = await Promise.all([userApi.getAllUsers(), tiersStore.load()])

    if (response.success && response.data?.items) {
      const staffTiers = new Set(tiersStore.tiers.filter((t) => t.staff).map((t) => t.name))
      availableInstructors.value = response.data.items.filter((user: User) =>
        staffTiers.has(user.role)
      )
    }
  } catch (err) {
    console.error('Error loading instructors:', err)
  }
}

const formatAssessmentType = (type: AssessmentType): string => {
  const types = {
    practical: 'Practical Assessment',
    written: 'Written Test',
    both: 'Practical + Written',
    observation_only: 'Observation Only',
  }
  return types[type] || type
}

const startTraining = async () => {
  try {
    loading.value = true
    error.value = ''

    // Built rather than sent whole. "Self-study (No instructor)" is
    // `<option value="">`, so choosing it deliberately sets instructor_id to
    // the empty string -- and the field is `Option<Uuid>` server-side, which
    // refuses "" with a 422. Leaving the dropdown untouched works, because the
    // form initialises the field to undefined; it is picking the option that
    // breaks, which is why this survived until somebody chose it.
    //
    // Absent is what "no instructor" means. Same for a note nobody wrote: the
    // column is nullable, and "" is not the same fact as null.
    const payload: StartTrainingRequest = {
      training_step_id: form.value.training_step_id,
    }
    if (form.value.instructor_id) {
      payload.instructor_id = form.value.instructor_id
    }
    if (form.value.notes?.trim()) {
      payload.notes = form.value.notes.trim()
    }

    const response = await trainingApi.startTrainingSession(props.user.id, payload)

    if (response.success) {
      emit('started')
    } else {
      error.value = response.error || 'Failed to start training session'
    }
  } catch (err: any) {
    error.value = err.message || 'Failed to start training session'
  } finally {
    loading.value = false
  }
}

// Lifecycle
onMounted(() => {
  void loadInstructors()
})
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
