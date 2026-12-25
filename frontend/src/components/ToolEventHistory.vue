<template>
  <ModalShell :title="`${tool.name} - Event History`" size="lg" @close="$emit('close')">
    <div v-if="loading" class="loading-state text-base-content/70">Loading events...</div>

    <div
      v-else-if="error"
      class="error rounded-box border border-error/40 bg-error/10 p-4 text-center"
    >
      {{ error }}
    </div>

    <div v-else-if="events.length === 0" class="no-events text-base-content/70">
      No events recorded for this tool.
    </div>

    <div v-else class="events-list">
      <div
        v-for="event in events"
        :key="event.id"
        class="event-item bg-primary text-primary-content border border-base-300 rounded-box"
        :class="`event-${event.event_type}`"
      >
        <div class="event-header">
          <div class="event-type">
            <span class="event-icon">{{ getEventIcon(event.event_type) }}</span>
            {{ formatEventType(event.event_type) }}
          </div>
          <div class="event-date opacity-80">
            {{ formatDate(event.created_at) }}
          </div>
        </div>

        <div class="event-details">
          <div v-if="event.user_username" class="event-user opacity-80">
            By: {{ event.user_username }}
          </div>

          <div v-if="event.old_status || event.new_status" class="status-change">
            <span v-if="event.old_status" class="old-status badge badge-ghost">
              {{ formatStatus(event.old_status) }}
            </span>
            <span v-if="event.old_status && event.new_status" class="arrow opacity-80">→</span>
            <span v-if="event.new_status" class="new-status badge badge-success">
              {{ formatStatus(event.new_status) }}
            </span>
          </div>

          <div v-if="event.metadata" class="event-metadata opacity-80">
            <div v-if="event.metadata.scan_data" class="scan-data">
              Scan: {{ event.metadata.scan_data }}
            </div>
            <div v-if="event.metadata.checkout_duration" class="checkout-duration">
              Duration: {{ event.metadata.checkout_duration }}
            </div>
          </div>

          <div
            v-if="event.notes"
            class="event-notes bg-secondary text-secondary-content border border-base-300 rounded"
          >
            <strong>Notes:</strong> {{ event.notes }}
          </div>
        </div>
      </div>
    </div>

    <template #footer>
      <button class="btn btn-ghost" @click="$emit('close')">Close</button>
    </template>
  </ModalShell>
</template>

<script setup lang="ts">
import ModalShell from './ModalShell.vue'
import { ref, onMounted } from 'vue'
import { toolsApi } from '../utils/api'
import type { Tool, ToolEvent } from '../types/tools'

interface Props {
  tool: Tool
}

interface Emits {
  (e: 'close'): void
}

const props = defineProps<Props>()
defineEmits<Emits>()

// State
const events = ref<ToolEvent[]>([])
const loading = ref(false)
const error = ref('')

// Methods
const loadEvents = async () => {
  try {
    loading.value = true
    error.value = ''

    const response = await toolsApi.getToolEvents(props.tool.id)

    // The flag, not just the data. `getToolEvents` resolves with
    // `{ success: false, data: [] }` on failure, so reading only `data` turned
    // a 403 into "No events recorded for this tool." -- a statement of fact
    // about the tool rather than a report about the request.
    if (!response.success) {
      throw new Error(response.error || 'Failed to load tool events')
    }
    events.value = response.data || []
  } catch (err: any) {
    error.value = err.response?.data?.error || err.message || 'Failed to load tool events'
  } finally {
    loading.value = false
  }
}

const formatEventType = (eventType: string) => {
  return eventType.replace(/_/g, ' ').replace(/\b\w/g, (l) => l.toUpperCase())
}

const formatStatus = (status: string) => {
  return status.replace(/_/g, ' ').replace(/\b\w/g, (l) => l.toUpperCase())
}

const formatDate = (dateString: string) => {
  const date = new Date(dateString)
  return date.toLocaleString()
}

const getEventIcon = (eventType: string) => {
  const icons: Record<string, string> = {
    created: '🆕',
    status_change: '🔄',
    maintenance: '🔧',
    scan: '📱',
    checkout: '📤',
    return: '📥',
    deleted: '🗑️',
  }
  return icons[eventType] || '📝'
}

// Lifecycle
onMounted(() => {
  void loadEvents()
})
</script>

<style scoped>
.loading-state {
  text-align: center;
  padding: 2rem;
}

.no-events {
  text-align: center;
  padding: 2rem;
}

.events-list {
  display: flex;
  flex-direction: column;
  gap: 1rem;
}

.event-item {
  padding: 1rem;
  position: relative;
}

/* An event's kind, as a stripe down its leading edge in the theme's colours.
   The class is event-<event_type>. */
.event-item.event-created,
.event-item.event-return {
  @apply border-l-4 border-l-success;
}

.event-item.event-status_change {
  @apply border-l-4 border-l-info;
}

.event-item.event-maintenance {
  @apply border-l-4 border-l-warning;
}

.event-item.event-scan {
  @apply border-l-4 border-l-accent;
}

.event-item.event-checkout {
  @apply border-l-4 border-l-secondary;
}

.event-item.event-deleted {
  @apply border-l-4 border-l-error;
}

.event-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
  margin-bottom: 0.5rem;
}

.event-type {
  display: flex;
  align-items: center;
  font-weight: 600;
}

.event-icon {
  margin-right: 0.5rem;
}

.event-date {
  font-size: 0.9rem;
}

.event-details {
  display: flex;
  flex-direction: column;
  gap: 0.5rem;
}

.event-user {
  font-size: 0.9rem;
}

.status-change {
  display: flex;
  align-items: center;
  gap: 0.5rem;
  font-size: 0.9rem;
}

.event-metadata {
  font-size: 0.9rem;
}

.event-notes {
  padding: 0.75rem;
  font-size: 0.9rem;
  margin-top: 0.5rem;
}

@media (max-width: 768px) {
  .event-header {
    flex-direction: column;
    align-items: flex-start;
    gap: 0.25rem;
  }

  .status-change {
    flex-wrap: wrap;
  }
}
</style>
