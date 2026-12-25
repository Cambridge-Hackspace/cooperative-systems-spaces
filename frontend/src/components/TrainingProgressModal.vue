<template>
  <ModalShell
    title="Training Progress"
    :subtitle="step?.step_name"
    size="lg"
    @close="$emit('close')"
  >
    <div v-if="loading" class="loading-state text-base-content/70">Loading progress data...</div>

    <div v-else>
      <!-- Summary Stats -->
      <div class="stats-section">
        <div class="stat-card bg-base-200 border border-base-300 rounded-box">
          <div class="stat-number">{{ totalUsers }}</div>
          <div class="stat-label text-base-content/70">Total Users</div>
        </div>
        <div class="stat-card bg-base-200 border border-base-300 rounded-box">
          <div class="stat-number">{{ completedUsers }}</div>
          <div class="stat-label text-base-content/70">Completed</div>
        </div>
        <div class="stat-card bg-base-200 border border-base-300 rounded-box">
          <div class="stat-number">{{ inProgressUsers }}</div>
          <div class="stat-label text-base-content/70">In Progress</div>
        </div>
        <div class="stat-card bg-base-200 border border-base-300 rounded-box">
          <div class="stat-number">{{ failedUsers }}</div>
          <div class="stat-label text-base-content/70">Failed</div>
        </div>
      </div>

      <!-- Progress List -->
      <div class="progress-section">
        <h4>User Progress</h4>

        <!-- Filters -->
        <div class="filters">
          <select
            v-model="statusFilter"
            class="filter-select select select-bordered select-sm"
            @change="applyFilters"
          >
            <option value="">All Statuses</option>
            <option value="completed">Completed</option>
            <option value="in_progress">In Progress</option>
            <option value="failed">Failed</option>
            <option value="not_started">Not Started</option>
            <option value="expired">Expired</option>
          </select>

          <input
            v-model="searchQuery"
            type="text"
            placeholder="Search users..."
            class="search-input input input-bordered input-sm"
            @input="applyFilters"
          />
        </div>

        <div
          v-if="filteredProgress.length === 0"
          class="empty-state bg-base-200 rounded-box text-base-content/70"
        >
          <p v-if="allProgress.length === 0">No users have started this training step yet.</p>
          <p v-else>No users match the current filters.</p>
        </div>

        <div v-else class="progress-list">
          <div
            v-for="progress in paginatedProgress"
            :key="progress.id"
            class="progress-item border border-base-300 rounded-box hover:border-primary"
            :class="getProgressStatusClass(progress.status)"
          >
            <div class="user-info">
              <div class="user-name">
                {{ progress.user?.full_name || progress.user?.username || 'Unknown User' }}
              </div>
              <div class="user-details text-base-content/70">
                <span class="user-email">{{ progress.user?.email }}</span>
                <span class="user-role">{{ tiersStore.label(progress.user?.role) }}</span>
              </div>
            </div>

            <div class="progress-details">
              <div class="status-info">
                <span class="status-badge badge" :class="getStatusBadgeClass(progress.status)">
                  {{ formatStatus(progress.status) }}
                </span>
                <div class="dates">
                  <div v-if="progress.started_at" class="date-info text-base-content/70">
                    Started: {{ formatDate(progress.started_at) }}
                  </div>
                  <div v-if="progress.completed_at" class="date-info text-base-content/70">
                    Completed: {{ formatDate(progress.completed_at) }}
                  </div>
                  <div
                    v-if="progress.expires_at"
                    class="date-info expiry"
                    :class="
                      isExpired(progress.expires_at)
                        ? 'expired font-medium text-error'
                        : 'text-base-content/70'
                    "
                  >
                    {{ isExpired(progress.expires_at) ? 'Expired:' : 'Expires:' }}
                    {{ formatDate(progress.expires_at) }}
                  </div>
                </div>
              </div>

              <div v-if="progress.assessment_score !== null" class="assessment-info">
                <div class="score">Score: {{ progress.assessment_score }}%</div>
                <div
                  v-if="step?.passing_score"
                  class="passing-indicator badge"
                  :class="
                    progress.assessment_score >= step.passing_score
                      ? 'passed badge-success'
                      : 'badge-error'
                  "
                >
                  {{ progress.assessment_score >= step.passing_score ? 'PASS' : 'FAIL' }} ({{
                    step.passing_score
                  }}% required)
                </div>
              </div>

              <div v-if="progress.instructor" class="instructor-info text-base-content/70">
                <div class="instructor">
                  Instructor:
                  {{ progress.instructor.full_name || progress.instructor.username }}
                </div>
              </div>

              <div v-if="progress.notes" class="notes bg-base-200 rounded-box">
                <strong>Notes:</strong> {{ progress.notes }}
              </div>
            </div>
          </div>
        </div>

        <!-- Pagination -->
        <div v-if="totalPages > 1" class="pagination border-t border-base-300">
          <button
            :disabled="currentPage === 1"
            class="btn btn-sm btn-ghost"
            @click="currentPage = Math.max(1, currentPage - 1)"
          >
            Previous
          </button>

          <span class="page-info text-base-content/70">
            Page {{ currentPage }} of {{ totalPages }} ({{ filteredProgress.length }} total)
          </span>

          <button
            :disabled="currentPage === totalPages"
            class="btn btn-sm btn-ghost"
            @click="currentPage = Math.min(totalPages, currentPage + 1)"
          >
            Next
          </button>
        </div>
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
import type { TrainingStep, UserTrainingProgress, TrainingStatus } from '../types'
import { useTiersStore } from '@/stores/tiers'
import ModalShell from './ModalShell.vue'

// A tier is shown by its label (#301).
const tiersStore = useTiersStore()
void tiersStore.load()

interface Props {
  step: TrainingStep | null
}

const props = defineProps<Props>()

defineEmits<{
  close: []
}>()

const loading = ref(false)
const error = ref('')
const allProgress = ref<UserTrainingProgress[]>([])
const statusFilter = ref('')
const searchQuery = ref('')
const currentPage = ref(1)
const pageSize = 10

const filteredProgress = computed(() => {
  let filtered = allProgress.value

  // Filter by status
  if (statusFilter.value) {
    filtered = filtered.filter((p) => p.status === statusFilter.value)
  }

  // Filter by search query
  if (searchQuery.value.trim()) {
    const search = searchQuery.value.toLowerCase()
    filtered = filtered.filter((p) => {
      const user = p.user
      return (
        user?.full_name?.toLowerCase().includes(search) ||
        user?.username?.toLowerCase().includes(search) ||
        user?.email?.toLowerCase().includes(search) ||
        p.notes?.toLowerCase().includes(search)
      )
    })
  }

  return filtered
})

const paginatedProgress = computed(() => {
  const start = (currentPage.value - 1) * pageSize
  const end = start + pageSize
  return filteredProgress.value.slice(start, end)
})

const totalPages = computed(() => {
  return Math.ceil(filteredProgress.value.length / pageSize)
})

// Stats computed properties
const totalUsers = computed(() => allProgress.value.length)
const completedUsers = computed(
  () => allProgress.value.filter((p) => p.status === 'completed').length
)
const inProgressUsers = computed(
  () => allProgress.value.filter((p) => p.status === 'in_progress').length
)
const failedUsers = computed(() => allProgress.value.filter((p) => p.status === 'failed').length)

const loadProgress = () => {
  if (!props.step) return

  loading.value = true
  try {
    // In a real implementation, you'd have an endpoint to get all user progress for a training step
    // For now, we'll simulate this
    error.value =
      'Training progress viewing is not fully implemented yet. This would show all users who have attempted this training step.'
  } catch (err: any) {
    error.value = err.message || 'Failed to load training progress'
  } finally {
    loading.value = false
  }
}

const applyFilters = () => {
  currentPage.value = 1
}

// The row's status stripe, on the theme's status colours. The progress-* name
// stays for anything that selects on it.
const PROGRESS_TONES: Record<string, string> = {
  completed: 'border-l-4 border-l-success bg-success/5',
  'in-progress': 'border-l-4 border-l-warning bg-warning/5',
  failed: 'border-l-4 border-l-error bg-error/5',
  expired: 'border-l-4 border-l-neutral bg-neutral/5',
}

const getProgressStatusClass = (status: TrainingStatus): string => {
  const name = status.replace('_', '-')
  return `progress-${name} ${PROGRESS_TONES[name] ?? ''}`.trim()
}

const getStatusBadgeClass = (status: TrainingStatus): string => {
  switch (status) {
    case 'completed':
      return 'badge-success'
    case 'in_progress':
      return 'badge-warning'
    case 'failed':
      return 'badge-error'
    case 'expired':
      return 'badge-neutral'
    default:
      return 'badge-ghost'
  }
}

const formatStatus = (status: TrainingStatus): string => {
  const statusMap = {
    not_started: 'Not Started',
    in_progress: 'In Progress',
    completed: 'Completed',
    failed: 'Failed',
    expired: 'Expired',
  }
  return statusMap[status] || status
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

const isExpired = (dateString: string): boolean => {
  return new Date(dateString) <= new Date()
}

watch(
  () => props.step,
  (newStep) => {
    if (newStep) {
      void loadProgress()
    }
  },
  { immediate: true }
)

onMounted(() => {
  if (props.step) {
    void loadProgress()
  }
})
</script>

<style scoped>
.loading-state {
  text-align: center;
  padding: 2rem;
}

.stats-section {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(120px, 1fr));
  gap: 1rem;
  margin-bottom: 2rem;
}

.stat-card {
  padding: 1rem;
  text-align: center;
}

.stat-number {
  font-size: 1.5rem;
  font-weight: bold;
  margin-bottom: 0.25rem;
}

.stat-label {
  font-size: 0.9rem;
}

.progress-section h4 {
  margin-bottom: 1rem;
}

.filters {
  display: flex;
  gap: 1rem;
  margin-bottom: 1rem;
  align-items: center;
}

.search-input {
  flex: 1;
  max-width: 300px;
}

.empty-state {
  text-align: center;
  padding: 2rem;
}

.progress-list {
  display: flex;
  flex-direction: column;
  gap: 1rem;
}

.progress-item {
  padding: 1rem;
  transition: border-color 0.2s;
}

.user-info {
  margin-bottom: 0.5rem;
}

.user-name {
  font-weight: 500;
  margin-bottom: 0.25rem;
}

.user-details {
  display: flex;
  gap: 1rem;
  font-size: 0.9rem;
}

.progress-details {
  display: flex;
  flex-direction: column;
  gap: 0.5rem;
}

.status-info {
  display: flex;
  align-items: center;
  gap: 1rem;
  flex-wrap: wrap;
}

.status-badge {
  font-size: 0.75rem;
  font-weight: 600;
  text-transform: uppercase;
}

.dates {
  display: flex;
  gap: 1rem;
  flex-wrap: wrap;
}

.date-info {
  font-size: 0.8rem;
}

.assessment-info {
  display: flex;
  gap: 1rem;
  align-items: center;
}

.score {
  font-weight: 500;
}

.passing-indicator {
  font-size: 0.8rem;
  font-weight: 600;
}

.instructor-info {
  font-size: 0.9rem;
}

.notes {
  font-size: 0.9rem;
  padding: 0.5rem;
}

.pagination {
  display: flex;
  justify-content: center;
  align-items: center;
  gap: 1rem;
  margin-top: 1rem;
  padding-top: 1rem;
}

.page-info {
  font-size: 0.9rem;
}

.modal-footer {
  display: flex;
  justify-content: flex-end;
  gap: 1rem;
  padding-top: 1rem;
  margin-top: 1rem;
}

@media (max-width: 768px) {
  .filters {
    flex-direction: column;
    align-items: stretch;
  }

  .search-input {
    max-width: none;
  }

  .status-info,
  .dates {
    flex-direction: column;
    gap: 0.25rem;
  }

  .assessment-info {
    flex-direction: column;
    align-items: flex-start;
  }
}
</style>
