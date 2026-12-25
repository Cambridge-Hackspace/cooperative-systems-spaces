<template>
  <ModalShell
    :title="tool.name"
    subtitle="Complete training to access this tool"
    size="lg"
    @close="closeModal"
  >
    <!-- Admin Actions -->
    <div
      v-if="canManageTraining && (trainingOverview?.steps?.length || 0) > 0"
      class="admin-section border-t border-base-300"
    >
      <h4>Training Management</h4>
      <div class="admin-actions">
        <button class="btn btn-primary" @click="addNewStep">Add Training Step</button>
        <button class="btn btn-secondary" @click="viewTrainingHistory">
          View Training Records
        </button>
      </div>
    </div>

    <!-- Training History Modal -->
    <div
      v-if="showTrainingHistory"
      class="training-history border border-base-300 rounded-box mb-6"
    >
      <div class="history-panel">
        <div class="history-header border-b border-base-300">
          <h4>📋 Training History - {{ tool.name }}</h4>
          <button
            type="button"
            class="history-close btn btn-ghost btn-sm btn-square"
            aria-label="Close training history"
            @click="showTrainingHistory = false"
          >
            &times;
          </button>
        </div>

        <div class="history-body">
          <div v-if="loadingTrainingHistory" class="loading-state text-base-content/70">
            <span class="loading loading-spinner loading-lg text-primary"></span>
            <p>Loading training history...</p>
          </div>

          <div
            v-else-if="trainingHistoryError"
            class="history-error rounded-box border border-error/40 bg-error/10 p-4"
          >
            <p>{{ trainingHistoryError }}</p>
            <button class="btn btn-primary" @click="viewTrainingHistory">Try Again</button>
          </div>

          <div v-else>
            <div v-if="trainingHistory.length === 0" class="no-history">
              <p>No training records found for this tool.</p>
            </div>

            <div v-else class="history-list">
              <div class="history-filters">
                <input type="date" placeholder="Start Date" class="input input-bordered input-sm" />
                <input type="date" placeholder="End Date" class="input input-bordered input-sm" />
                <select class="select select-bordered select-sm">
                  <option value="">All Statuses</option>
                  <option value="completed">Completed</option>
                  <option value="partial">Partial</option>
                  <option value="failed">Failed</option>
                </select>
              </div>

              <div class="history-table">
                <table class="table table-sm">
                  <thead>
                    <tr>
                      <th>Date</th>
                      <th>Step</th>
                      <th>Trainee</th>
                      <th>Trainer</th>
                      <th>Status</th>
                      <th>Duration</th>
                      <th>Notes</th>
                    </tr>
                  </thead>
                  <tbody>
                    <tr v-for="record in trainingHistory" :key="record.id">
                      <td>{{ formatDate(record.training_date) }}</td>
                      <td>Step {{ record.step_number }}: {{ record.step_name }}</td>
                      <td>{{ record.trainee_name }}</td>
                      <td>{{ record.trainer_name }}</td>
                      <td>
                        <span :class="'status-' + record.completion_status.toLowerCase()">
                          {{ record.completion_status }}
                        </span>
                      </td>
                      <td>
                        {{ record.minutes_trained ? record.minutes_trained + ' min' : 'N/A' }}
                      </td>
                      <td>{{ record.notes || 'No notes' }}</td>
                    </tr>
                  </tbody>
                </table>
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>

    <div v-if="loading" class="loading-state text-base-content/70">
      <span class="loading loading-spinner loading-lg text-primary"></span>
      <p>Loading training information...</p>
    </div>

    <div v-else-if="error" class="error-message rounded-box border border-error/40 bg-error/10 p-4">
      <h4>Unable to Load Training Information</h4>
      <p>{{ error }}</p>
      <div class="error-actions">
        <button class="btn btn-primary" @click="loadTrainingOverview">Try Again</button>
        <button v-if="canManageTraining" class="btn btn-secondary" @click="showSetupModal = true">
          Set Up Training
        </button>
      </div>
    </div>

    <div
      v-else-if="
        !tool.requires_training || !trainingOverview || trainingOverview.steps.length === 0
      "
    >
      <!-- No Training Steps -->
      <div class="no-training">
        <div class="no-training-icon">🛠️</div>
        <h4>No Training Required</h4>
        <p class="text-base-content/70">
          This tool does not require any special training. You can use it freely.
        </p>
        <div v-if="canManageTraining" class="admin-actions">
          <p class="admin-note rounded-box border border-warning/40 bg-warning/10 p-3">
            As an administrator, you can set up training requirements for this tool.
          </p>
          <button class="btn btn-primary" @click="showSetupModal = true">
            Set Up Training Requirements
          </button>
        </div>
      </div>
    </div>

    <div v-else>
      <!-- Training Overview -->
      <div class="training-overview">
        <!-- Overall Progress -->
        <div class="progress-section bg-secondary text-secondary-content rounded-box mt-4">
          <div class="progress-header">
            <h4>Your Training Progress</h4>
            <div class="progress-percentage">
              {{ Math.round(trainingOverview.overall_progress) }}% Complete
            </div>
          </div>

          <div class="progress-bar-container">
            <div class="progress-bar bg-base-200">
              <div
                class="progress-fill bg-success"
                :style="{ width: trainingOverview.overall_progress + '%' }"
              ></div>
            </div>
          </div>

          <div class="access-status">
            <div
              v-if="trainingOverview.can_access_tool"
              class="access-granted rounded-md p-3 bg-success text-success-content"
            >
              <div class="status-icon">✅</div>
              <div class="status-text">
                <strong>Training Complete - Tool Access Granted</strong>
                <p>You have completed all required training and can now use this tool.</p>
              </div>
            </div>
            <div v-else class="access-pending rounded-md p-3 bg-warning text-warning-content">
              <div class="status-icon">⏳</div>
              <div class="status-text">
                <strong>Training Required</strong>
                <p>Complete the training steps below to access this tool.</p>
              </div>
            </div>
          </div>
        </div>

        <!-- Training Steps -->
        <div class="steps-section">
          <h4>Training Steps</h4>
          <div class="steps-list">
            <div
              v-for="stepWithProgress in trainingOverview.steps"
              :key="stepWithProgress.step.id"
              class="step-item bg-secondary text-secondary-content rounded-md"
              :class="getStepStatusClass(stepWithProgress)"
            >
              <div class="step-number" :class="getStepNumberClass(stepWithProgress)">
                <span
                  v-if="stepWithProgress.user_progress?.status === 'completed'"
                  class="checkmark"
                  >✓</span
                >
                <span v-else>{{ stepWithProgress.step.step_number }}</span>
              </div>

              <div class="step-content">
                <div class="step-header">
                  <h5>{{ stepWithProgress.step.step_name }}</h5>
                  <!--                      <div class="step-status-badge" :class="getStatusBadgeClass(stepWithProgress)">-->
                  <!--                        {{ formatStepStatus(stepWithProgress) }}-->
                  <!--                      </div>-->
                </div>

                <p class="step-description opacity-80">{{ stepWithProgress.step.description }}</p>

                <p
                  v-if="documentLink(stepWithProgress.step)"
                  class="step-materials"
                  data-test="step-materials"
                >
                  <router-link
                    v-if="documentIsInternal(stepWithProgress.step)"
                    :to="documentLink(stepWithProgress.step) as string"
                  >
                    Safety documentation
                  </router-link>
                  <a
                    v-else
                    :href="documentLink(stepWithProgress.step) as string"
                    target="_blank"
                    rel="noopener noreferrer"
                  >
                    Safety documentation
                  </a>
                </p>

                <div class="step-meta">
                  <span class="assessment-type">
                    {{ formatAssessmentType(stepWithProgress.step.assessment_type) }}
                  </span>
                  <span v-if="stepWithProgress.step.passing_score" class="passing-score">
                    {{ stepWithProgress.step.passing_score }} % required
                  </span>
                  <span v-if="stepWithProgress.step.expires_after_days" class="expiry-info">
                    Valid for {{ stepWithProgress.step.expires_after_days }} days
                  </span>
                </div>

                <!-- Progress Details -->
                <div
                  v-if="stepWithProgress.user_progress"
                  class="progress-details bg-base-200 text-base-content"
                >
                  <div v-if="stepWithProgress.user_progress.started_at" class="progress-item">
                    <strong>Started:</strong>
                    {{ formatDate(stepWithProgress.user_progress.started_at) }}
                  </div>
                  <div v-if="stepWithProgress.user_progress.completed_at" class="progress-item">
                    <strong>Completed:</strong>
                    {{ formatDate(stepWithProgress.user_progress.completed_at) }}
                  </div>
                  <div v-if="stepWithProgress.user_progress.expires_at" class="progress-item">
                    <strong>Expires:</strong>
                    {{ formatDate(stepWithProgress.user_progress.expires_at) }}
                  </div>
                  <div v-if="stepWithProgress.user_progress.instructor_id" class="progress-item">
                    <strong>Instructor ID:</strong>
                    {{ stepWithProgress.user_progress.instructor_id }}
                  </div>
                  <div
                    v-if="stepWithProgress.user_progress.assessment_score !== null"
                    class="progress-item"
                  >
                    <strong>Score:</strong>
                    {{ stepWithProgress.user_progress.assessment_score }} %
                  </div>
                  <div v-if="stepWithProgress.user_progress.notes" class="progress-item notes">
                    <strong>Notes:</strong> {{ stepWithProgress.user_progress.notes }}
                  </div>
                </div>
              </div>

              <!-- Action Buttons -->
              <div class="step-actions">
                <!-- Admin Edit Button -->
                <button
                  v-if="canManageTraining"
                  class="btn btn-sm btn-secondary"
                  @click="editStep(stepWithProgress.step)"
                >
                  Edit Step
                </button>

                <!-- User Training Actions -->
                <button
                  v-if="
                    stepWithProgress.is_available &&
                    !stepWithProgress.user_progress &&
                    canStartTraining &&
                    !stepWithProgress.step.self_attestable
                  "
                  class="btn btn-sm btn-primary"
                  @click="startTraining(stepWithProgress.step)"
                >
                  Start Training
                </button>

                <!--
                      The self-service confirmation. Its own branch, not a reuse
                      of Mark Complete: that one is `isInstructor`, which is
                      literally `canManageTraining`, so hanging this off it would
                      show the box to staff and to nobody else -- the exact
                      inversion of what it is for.

                      Shown only when the subject is the signed-in user. An
                      admin viewing somebody else's training must not be able to
                      tick "I have read this" on their behalf; that would
                      reintroduce, through the UI, the very thing the server
                      gate refuses.
                    -->
                <label v-if="canAttest(stepWithProgress)" class="attest" data-test="attest">
                  <input
                    type="checkbox"
                    class="checkbox checkbox-sm"
                    :checked="isAcknowledged(stepWithProgress)"
                    :disabled="
                      isAcknowledged(stepWithProgress) || attesting === stepWithProgress.step.id
                    "
                    data-test="attest-box"
                    @change="acknowledge(stepWithProgress)"
                  />
                  <span v-if="isAcknowledged(stepWithProgress)" class="attest-done">
                    <!--
                          The date only when there is one. `formatDate` takes a
                          string, this is `string | undefined`, and the base
                          tsconfig has strictNullChecks off -- so the unguarded
                          version type-checked and rendered "Invalid Date".
                        -->
                    Confirmed<template v-if="stepWithProgress.user_progress?.completed_at">
                      {{ formatDate(stepWithProgress.user_progress.completed_at) }}</template
                    >
                  </span>
                  <span v-else>I have read this safety documentation</span>
                </label>

                <button
                  v-if="stepWithProgress.user_progress?.status === 'in_progress' && isInstructor"
                  class="btn btn-sm btn-success"
                  @click="completeTraining(stepWithProgress.step)"
                >
                  Mark Complete
                </button>

                <button
                  v-if="stepWithProgress.user_progress?.status === 'failed'"
                  class="btn btn-sm btn-secondary"
                  @click="retryTraining(stepWithProgress.step)"
                >
                  Retry Training
                </button>

                <!--                    <div v-if="!stepWithProgress.is_available && !stepWithProgress.user_progress" class="step-locked">-->
                <!--                      <span class="lock-icon">🔒</span>-->
                <!--                      <span class="lock-text">Complete prerequisites first</span>-->
                <!--                    </div>-->
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>

    <template #footer>
      <button class="btn btn-ghost" @click="closeModal">Close</button>
    </template>

    <!-- Start Training Modal -->
    <!--
      `subjectUser`, not `user`. The `user` prop is optional and ToolCard --
      the only route a member has to this modal -- does not pass it, so these
      were `:user="user!"` asserting a value that was `undefined` on every
      member's path. A non-null assertion is a compile-time claim and does
      nothing at runtime, so StartTrainingModal took `undefined` for a required
      prop and threw on `props.user.id`.

      Guarded in the `v-if` rather than asserted, so the template states the
      condition it depends on instead of promising it.
    -->
    <StartTrainingModal
      v-if="showStartModal && selectedStep && subjectUser"
      :step="selectedStep"
      :user="subjectUser"
      @close="showStartModal = false"
      @started="onTrainingStarted"
    />
    <!-- Complete Training Modal -->
    <CompleteTrainingModal
      v-if="showCompleteModal && selectedStep && subjectUser"
      :step="selectedStep"
      :user="subjectUser"
      @close="showCompleteModal = false"
      @completed="onTrainingCompleted"
    />

    <!-- Training Setup Modal -->
    <ToolTrainingSetupModal
      v-if="showSetupModal"
      :tool="tool"
      @close="showSetupModal = false"
      @created="onTrainingSetupCreated"
    />

    <!-- Edit Training Step Modal -->
    <EditTrainingStepModal
      v-if="showEditStepModal && selectedStep"
      :step="selectedStep"
      :tool="tool"
      :existing-steps="trainingOverview?.steps?.map((s) => s.step) || []"
      @close="showEditStepModal = false"
      @step-updated="onStepUpdated"
      @step-deleted="onStepDeleted"
    />

    <!-- Create Training Step Modal -->
    <CreateTrainingStepModal
      v-if="showCreateStepModal"
      :tools="[tool]"
      @close="showCreateStepModal = false"
      @created="onStepCreated"
    />
  </ModalShell>
</template>

<script setup lang="ts">
import { ref, computed, onMounted, watch } from 'vue'
import { useAuthStore } from '../stores/auth'
import ModalShell from './ModalShell.vue'
import { trainingApi } from '../utils/api'
import { userApi } from '../utils/api'
import type {
  Tool,
  TrainingStep,
  ToolTrainingOverview,
  TrainingStepWithProgress,
  AssessmentType,
  User,
} from '../types'
import StartTrainingModal from './StartTrainingModal.vue'
import CompleteTrainingModal from './CompleteTrainingModal.vue'
import ToolTrainingSetupModal from './ToolTrainingSetupModal.vue'
import CreateTrainingStepModal from './CreateTrainingStepModal.vue'
import EditTrainingStepModal from './EditTrainingStepModal.vue'
import { materialsUrlError } from '@/lib/trainingMaterials'

interface Props {
  tool: Tool
  user?: User
}

const props = defineProps<Props>()
const emit = defineEmits<{
  close: []
  'training-updated': []
  'training-status-changed': [toolId: string, canAccessTool: boolean]
}>()

const auth = useAuthStore()

// State
const trainingOverview = ref<ToolTrainingOverview | null>(null)
const loading = ref(false)
const error = ref('')
const showStartModal = ref(false)
const showCompleteModal = ref(false)
const showSetupModal = ref(false)
const showEditStepModal = ref(false)
const showCreateStepModal = ref(false)
const trainingHistory = ref<any[]>([])
const showTrainingHistory = ref(false)
const loadingTrainingHistory = ref(false)
const trainingHistoryError = ref('')
const selectedStep = ref<TrainingStep | null>(null)

// Computed
const canManageTraining = computed(() => auth.isStaff) // staff access, not a role name (#301)

const isInstructor = computed(() => {
  return canManageTraining.value
})

const canStartTraining = computed(() => {
  return !!auth.user // User must be logged in
})

// The step whose confirmation is in flight, so one tick cannot be double-fired
// and the others stay live.
const attesting = ref<string | null>(null)

// Whose training this modal is showing. `loadTrainingOverview` accepts the
// string 'me', but the write endpoints take `Path<Uuid>` and would reject it,
// so the id has to be real for anything that records something.
const subjectId = computed(() => subjectUser.value?.id ?? null)

// Whose training this modal acts on. The `user` prop names somebody else --
// staff looking at a member -- and is absent on the path a member takes to
// their own, where the subject is whoever is signed in.
const subjectUser = computed(() => props.user ?? auth.user ?? null)
const viewingSelf = computed(
  () => !!auth.user && !!subjectId.value && subjectId.value === auth.user.id
)

const documentLink = (step: TrainingStep): string | null => {
  const raw = step.training_materials_url?.trim()
  // The same allowlist the step editor validates against. Checked again on the
  // way out because the editor is not the only way a row can have been written:
  // the API accepts this field directly, and Vue does not sanitise an href or a
  // router-link target.
  if (!raw || materialsUrlError(raw)) return null
  return raw
}

// A relative reference is a page on this site, so it belongs to the router
// rather than to a full page load. `isSafeLinkUrl` already established there is
// no scheme to smuggle; this only has to tell the two shapes apart.
const documentIsInternal = (step: TrainingStep): boolean => {
  const raw = documentLink(step)
  return !!raw && raw.startsWith('/')
}

const isAcknowledged = (s: TrainingStepWithProgress): boolean =>
  s.user_progress?.status === 'completed'

const canAttest = (s: TrainingStepWithProgress): boolean =>
  !!s.step.self_attestable && viewingSelf.value

const acknowledge = async (s: TrainingStepWithProgress) => {
  const userId = subjectId.value
  if (!userId || !canAttest(s) || isAcknowledged(s)) return

  attesting.value = s.step.id
  error.value = ''
  try {
    // Two calls, because completing is an UPDATE and needs the progress row to
    // exist. `start_training_session` upserts, so this is safe to repeat and
    // survives a re-confirmation after the certification expires.
    const started = await trainingApi.startTrainingSession(userId, {
      training_step_id: s.step.id,
    })
    if (!started.success) {
      error.value = started.error || 'Failed to record your confirmation'
      return
    }

    const finished = await trainingApi.completeTrainingSession(userId, {
      training_step_id: s.step.id,
      passed: true,
    })
    if (!finished.success) {
      error.value = finished.error || 'Failed to record your confirmation'
      return
    }

    await loadTrainingOverview()
    emit('training-updated')
  } catch (err: any) {
    error.value = err.message || 'Failed to record your confirmation'
  } finally {
    attesting.value = null
  }
}

// Methods
const closeModal = () => {
  emit('close')
}

const loadTrainingOverview = async () => {
  try {
    loading.value = true
    error.value = ''

    const userId = props.user?.id || 'me'
    console.log('Loading training overview for tool:', props.tool.id, 'user:', userId)

    const response = await trainingApi.getToolTrainingOverview(props.tool.id, userId)
    console.log('Training overview response:', response)

    if (response.success && response.data) {
      trainingOverview.value = response.data
      console.log('Training overview loaded:', response.data)
      console.log('Steps count:', response.data.steps?.length || 0)
      emit('training-status-changed', props.tool.id, response.data.can_access_tool)
    } else {
      error.value = response.error || 'Failed to load training overview'
      console.log('Training overview error:', error.value)
    }
  } catch (err: any) {
    error.value = err.message || 'Failed to load training overview'
    console.error('Error loading training overview:', err)
  } finally {
    loading.value = false
  }
}

const getStepStatusClass = (stepWithProgress: TrainingStepWithProgress): string => {
  if (!stepWithProgress.user_progress) {
    return stepWithProgress.is_available ? 'step-available' : 'step-locked'
  }

  const status = stepWithProgress.user_progress.status
  return `step-${status.replace('_', '-')}`
}

const getStepNumberClass = (stepWithProgress: TrainingStepWithProgress): string => {
  if (!stepWithProgress.user_progress) {
    return stepWithProgress.is_available ? 'number-available' : 'number-locked'
  }

  const status = stepWithProgress.user_progress.status
  switch (status) {
    case 'completed':
      return 'number-completed'
    case 'in_progress':
      return 'number-in-progress'
    case 'failed':
      return 'number-failed'
    case 'expired':
      return 'number-expired'
    default:
      return 'number-not-started'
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

const formatDate = (dateString: string): string => {
  return new Date(dateString).toLocaleDateString('en-US', {
    year: 'numeric',
    month: 'short',
    day: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
  })
}

const startTraining = (step: TrainingStep) => {
  selectedStep.value = step
  showStartModal.value = true
}

const completeTraining = (step: TrainingStep) => {
  selectedStep.value = step
  showCompleteModal.value = true
}

const retryTraining = (step: TrainingStep) => {
  startTraining(step)
}

const onTrainingStarted = () => {
  showStartModal.value = false
  selectedStep.value = null
  void loadTrainingOverview()
  emit('training-updated')
}

const onTrainingCompleted = () => {
  showCompleteModal.value = false
  selectedStep.value = null
  void loadTrainingOverview()
  emit('training-updated')
}

const onTrainingSetupCreated = () => {
  showSetupModal.value = false
  void loadTrainingOverview()
  emit('training-updated')
}

const addNewStep = () => {
  showCreateStepModal.value = true
}

const editStep = (step: TrainingStep) => {
  selectedStep.value = step
  showEditStepModal.value = true
}

const onStepCreated = () => {
  showCreateStepModal.value = false
  void loadTrainingOverview()
  emit('training-updated')
}

const onStepUpdated = () => {
  showEditStepModal.value = false
  selectedStep.value = null
  void loadTrainingOverview()
  emit('training-updated')
}

const onStepDeleted = () => {
  void loadTrainingOverview()
  showEditStepModal.value = false
  selectedStep.value = null
  emit('training-updated')
}

const viewTrainingHistory = async () => {
  try {
    showTrainingHistory.value = true
    loadingTrainingHistory.value = true
    trainingHistoryError.value = ''

    const response = await userApi.getTrainingHistory(props.tool.id)

    if (response.success && response.data) {
      trainingHistory.value = response.data
    } else {
      trainingHistoryError.value = response.error || 'Failed to load training history'
    }
  } catch (error: any) {
    console.error('Error loading training history:', error)
    trainingHistoryError.value = error.message || 'Failed to load training history'
  } finally {
    loadingTrainingHistory.value = false
  }
}

// Lifecycle
onMounted(() => {
  void loadTrainingOverview()
})

// Watch for tool changes
watch(
  () => props.tool.id,
  () => {
    void loadTrainingOverview()
  }
)
</script>

<style scoped>
.loading-state {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 1rem;
  padding: 3rem;
}

.loading-state p {
  margin: 0;
}

.training-history {
  padding: 1rem;
}

.history-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
  padding-bottom: 0.75rem;
  margin-bottom: 1rem;
}

.history-header h4 {
  margin: 0;
}

.history-filters {
  display: flex;
  gap: 0.5rem;
  flex-wrap: wrap;
  margin-bottom: 1rem;
}

.history-table {
  overflow-x: auto;
}

.history-error {
  margin-bottom: 1rem;
}

.error-message {
  text-align: center;
}

.error-message h4 {
  margin: 0 0 1rem 0;
}

.error-actions {
  display: flex;
  gap: 1rem;
  justify-content: center;
  margin-top: 1.5rem;
}

.no-training {
  text-align: center;
  padding: 3rem 1rem;
}

.no-training-icon {
  font-size: 3rem;
  margin-bottom: 1rem;
}

.no-training h4 {
  margin: 0 0 1rem 0;
}

.no-training p {
  margin-bottom: 2rem;
}

.admin-note {
  margin: 1.5rem 0;
}

.training-overview {
  display: flex;
  flex-direction: column;
  gap: 2rem;
}

.progress-section {
  padding: 1.5rem;
}

.progress-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
  margin-bottom: 1rem;
}

.progress-header h4 {
  margin: 0;
}

.progress-percentage {
  font-size: 1.25rem;
  font-weight: bold;
}

.progress-bar-container {
  margin-bottom: 1.5rem;
}

.progress-bar {
  width: 100%;
  height: 12px;
  border-radius: 6px;
  overflow: hidden;
}

.progress-fill {
  height: 100%;
  transition: width 0.3s ease;
}

.access-status {
  display: flex;
  align-items: center;
  gap: 1rem;
  padding: 1rem;
  border-radius: 6px;
}

.access-granted,
.access-pending {
  display: flex;
  align-items: center;
  gap: 1rem;
}

.status-icon {
  font-size: 1.5rem;
  flex-shrink: 0;
}

.status-text strong {
  display: block;
  margin-bottom: 0.25rem;
}

.status-text p {
  margin: 0;
}

.steps-section h4 {
  margin-bottom: 1rem;
}

.steps-list {
  display: flex;
  flex-direction: column;
  gap: 1rem;
}

.step-item {
  display: flex;
  align-items: flex-start;
  gap: 1rem;
  padding: 1.5rem;
  transition: all 0.2s;
  @apply border border-base-300;
}

.step-item:hover {
  @apply shadow-md;
}

/* A step's state, as a stripe down its leading edge in the theme's status
   colours. The class names are getStepStatusClass's. */
.step-available {
  @apply border-l-4 border-l-success;
}

.step-locked {
  opacity: 0.7;
  @apply border-l-4 border-l-neutral;
}

.step-in-progress {
  @apply border-l-4 border-l-warning;
}

.step-completed {
  @apply border-l-4 border-l-success;
}

.step-failed {
  @apply border-l-4 border-l-error;
}

.step-expired {
  @apply border-l-4 border-l-warning;
}

.step-number {
  position: relative;
  display: flex;
  align-items: center;
  justify-content: center;
  flex-shrink: 0;
  width: 40px;
  height: 40px;
  border-radius: 50%;
  font-weight: bold;
  font-size: 1rem;
  @apply bg-primary text-primary-content;
}

.number-completed {
  @apply bg-success text-success-content;
}

.checkmark {
  font-size: 1.2rem;
  font-weight: bold;
}

.step-content {
  flex: 1;
}

.step-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
  margin-bottom: 0.5rem;
}

.step-header h5 {
  margin: 0;
  font-size: 1.1rem;
}

.step-description {
  margin: 0 0 1rem 0;
  line-height: 1.5;
}

.step-meta {
  display: flex;
  gap: 1rem;
  flex-wrap: wrap;
  margin-bottom: 1rem;
  font-size: 0.9rem;
}

.step-meta > span {
  padding: 0.25rem 0.5rem;
  border-radius: 4px;
  @apply bg-base-200 text-base-content;
}

.progress-details {
  padding: 1rem;
  border-radius: 6px;
  margin-top: 1rem;
}

.progress-item {
  margin-bottom: 0.5rem;
  font-size: 0.9rem;
}

.progress-item:last-child {
  margin-bottom: 0;
}

.progress-item.notes {
  padding: 0.5rem;
  border-radius: 4px;
  @apply border border-base-300;
}

.step-actions {
  display: flex;
  flex-direction: column;
  gap: 0.5rem;
  align-items: flex-end;
  min-width: 120px;
}

.admin-section {
  padding-top: 2rem;
}

.admin-section h4 {
  margin-bottom: 1rem;
}

.admin-actions {
  display: flex;
  gap: 1rem;
  flex-wrap: wrap;
}

@media (max-width: 768px) {
  .step-item {
    flex-direction: column;
    gap: 1rem;
  }

  .step-actions {
    align-items: stretch;
    min-width: auto;
  }

  .step-header {
    flex-direction: column;
    align-items: flex-start;
    gap: 0.5rem;
  }

  .admin-actions,
  .error-actions {
    flex-direction: column;
  }
}
</style>
