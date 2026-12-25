<template>
  <ModalShell title="Create New Tool" @close="$emit('close')">
    <form class="tool-form" @submit.prevent="createTool">
      <div class="form-row">
        <div class="form-group">
          <label for="name">Name *</label>
          <input
            id="name"
            v-model="form.name"
            type="text"
            required
            placeholder="Tool name"
            class="input input-bordered w-full"
          />
        </div>

        <div class="form-group">
          <label for="category">Category *</label>
          <select
            id="category"
            v-model="form.category"
            class="select select-bordered w-full"
            required
          >
            <option value="">Select Category</option>
            <option value="saw">Saw</option>
            <option value="powertool">Power Tool</option>
            <option value="hand_tools">Hand Tools</option>
            <option value="measuring">Measuring</option>
            <option value="safety">Safety</option>
            <option value="other">Other</option>
          </select>
        </div>
      </div>

      <div class="form-group">
        <label for="description">Description</label>
        <textarea
          id="description"
          v-model="form.description"
          placeholder="Brief description of the tool"
          rows="3"
          class="textarea textarea-bordered w-full"
        ></textarea>
      </div>

      <div class="form-group">
        <label for="external_id">External ID</label>
        <input
          id="external_id"
          v-model="form.external_id"
          type="text"
          placeholder="External system ID (e.g., ToolPass device ID)"
          class="input input-bordered w-full"
        />
        <small class="help-text text-base-content/70"
          >Optional ID for external system integration (ToolPass, etc.). This is the short name
          firmware is configured with — set it before provisioning hardware, because changing it
          later stops a configured device matching.</small
        >
      </div>

      <div class="form-row">
        <div class="form-group">
          <label for="serial_number">Serial Number</label>
          <input
            id="serial_number"
            v-model="form.serial_number"
            type="text"
            placeholder="Serial number"
            class="input input-bordered w-full"
          />
        </div>

        <div class="form-group">
          <label for="barcode">Barcode</label>
          <input
            id="barcode"
            v-model="form.barcode"
            type="text"
            placeholder="Barcode or QR code"
            class="input input-bordered w-full"
          />
        </div>
      </div>

      <div class="form-row">
        <div class="form-group">
          <label for="location">Location</label>
          <input
            id="location"
            v-model="form.location"
            type="text"
            placeholder="Where the tool is stored"
            class="input input-bordered w-full"
          />
        </div>

        <div class="form-group">
          <label for="schedule_id">Usability schedule</label>
          <SchedulePicker
            :model-value="form.schedule_id ?? null"
            :schedules="schedules"
            @update:model-value="(v) => (form.schedule_id = v ?? undefined)"
          />
          <small class="help-text text-base-content/70"
            >Optional — restrict when the tool can be used.</small
          >
        </div>

        <div class="form-group">
          <label for="status">Initial Status</label>
          <select id="status" v-model="form.status" class="select select-bordered w-full">
            <option value="idle">Idle</option>
            <option value="maintenance">Maintenance</option>
            <option value="broken">Broken</option>
            <option value="repair">Repair</option>
          </select>
        </div>
      </div>

      <div class="form-row">
        <div class="form-group">
          <label for="purchase_date">Purchase Date</label>
          <input
            id="purchase_date"
            v-model="form.purchase_date"
            type="date"
            class="input input-bordered w-full"
          />
        </div>

        <div class="form-group">
          <label for="purchase_price">Purchase Price</label>
          <input
            id="purchase_price"
            v-model.number="form.purchase_price"
            type="number"
            step="0.01"
            placeholder="0.00"
            class="input input-bordered w-full"
          />
        </div>
      </div>

      <div class="form-group">
        <label class="checkbox-label">
          <input v-model="form.requires_training" type="checkbox" class="checkbox checkbox-sm" />
          Requires Training
        </label>
      </div>

      <fieldset v-if="toolBillingEnabled" class="form-group metered-billing">
        <legend>Metered billing</legend>
        <small class="help-text text-base-content/70">
          Set a flat fee and/or a per-minute rate to charge for using this tool. Leave both blank
          for a free (training-gated) tool.
        </small>
        <div class="form-row">
          <div class="form-group">
            <label for="usage_flat_fee">Flat fee per use</label>
            <input
              id="usage_flat_fee"
              v-model="form.usage_flat_fee"
              type="text"
              inputmode="decimal"
              placeholder="e.g. 0.50"
              class="input input-bordered w-full"
            />
          </div>
          <div class="form-group">
            <label for="usage_rate_per_min">Rate per minute</label>
            <input
              id="usage_rate_per_min"
              v-model="form.usage_rate_per_min"
              type="text"
              inputmode="decimal"
              placeholder="e.g. 0.20"
              class="input input-bordered w-full"
            />
          </div>
          <div class="form-group">
            <label for="usage_max_session_minutes">Max session minutes</label>
            <input
              id="usage_max_session_minutes"
              v-model.number="form.usage_max_session_minutes"
              type="number"
              min="1"
              placeholder="default"
              class="input input-bordered w-full"
            />
          </div>
        </div>
      </fieldset>

      <div class="form-group">
        <label for="maintenance_notes">Notes</label>
        <textarea
          id="maintenance_notes"
          v-model="form.maintenance_notes"
          placeholder="Additional notes about the tool"
          rows="3"
          class="textarea textarea-bordered w-full"
        ></textarea>
      </div>

      <div v-if="error" class="error alert alert-error mb-4" role="alert">
        {{ error }}
      </div>

      <div class="modal-actions border-t border-base-300">
        <button type="button" class="btn btn-ghost" @click="$emit('close')">Cancel</button>
        <button type="submit" class="btn btn-primary" :disabled="loading">
          {{ loading ? 'Creating...' : 'Create Tool' }}
        </button>
      </div>
    </form>
  </ModalShell>
</template>

<script setup lang="ts">
import ModalShell from './ModalShell.vue'
import { computed, onMounted, ref } from 'vue'
import { toolsApi, schedulesApi } from '../utils/api'
import type { NewTool, ToolCategory } from '../types/tools'
import { ToolStatus } from '../types/tools'
import type { Schedule } from '../types'
import SchedulePicker from './SchedulePicker.vue'
import { useConfigStore } from '@/stores/config'

interface Emits {
  (e: 'close'): void
  (e: 'created'): void
}

const emit = defineEmits<Emits>()

const configStore = useConfigStore()
const toolBillingEnabled = computed(() => configStore.toolBillingEnabled())

// State
const loading = ref(false)
const error = ref('')
const schedules = ref<Schedule[]>([])

const form = ref<NewTool & { schedule_id?: string | null }>({
  name: '',
  category: '' as ToolCategory,
  description: '',
  serial_number: '',
  barcode: '',
  external_id: '',
  location: '',
  status: ToolStatus.Idle,
  purchase_date: '',
  purchase_price: null,
  requires_training: false,
  maintenance_notes: '',
  schedule_id: null,
  usage_flat_fee: '',
  usage_rate_per_min: '',
  usage_max_session_minutes: undefined,
})

const loadSchedules = async () => {
  try {
    const r = await schedulesApi.list()
    if (r.success && r.data) schedules.value = r.data
  } catch {
    schedules.value = []
  }
}

// Methods
const createTool = async () => {
  try {
    loading.value = true
    error.value = ''

    // Clean up form data
    const toolData = { ...form.value }

    // Convert empty strings to null for optional fields
    Object.keys(toolData).forEach((key) => {
      if (toolData[key as keyof NewTool] === '') {
        ;(toolData as any)[key] = null
      }
    })

    const response = await toolsApi.createTool(toolData)

    // Read the flag. `createTool` catches its own rejection and resolves with
    // `{ success: false }`, so an unchecked `await` announced every refusal as
    // a success: `created` emitted, the parent refreshing a list that had not
    // changed, and nothing shown.
    if (!response.success) {
      error.value = response.error || 'Failed to create tool'
      return
    }
    emit('created')
  } catch (err: any) {
    error.value = err.response?.data?.error || err.message || 'Failed to create tool'
  } finally {
    loading.value = false
  }
}

onMounted(loadSchedules)
</script>

<style scoped>
.form-row {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 1rem;
  margin-bottom: 1rem;
}

.form-group {
  margin-bottom: 1rem;
}

.form-group label {
  display: block;
  margin-bottom: 0.5rem;
  font-weight: 600;
}

.form-group .checkbox-label {
  display: flex;
  align-items: center;
  gap: 0.5rem;
  cursor: pointer;
}

.form-group textarea {
  resize: vertical;
}

.modal-actions {
  display: flex;
  justify-content: flex-end;
  gap: 1rem;
  padding-top: 1rem;
}

@media (max-width: 768px) {
  .form-row {
    grid-template-columns: 1fr;
  }

  .modal-actions {
    flex-direction: column;
  }
}
</style>
