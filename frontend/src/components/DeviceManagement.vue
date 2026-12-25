<template>
  <div class="device-management">
    <div class="header-section">
      <h2>Device Management</h2>
      <button class="btn btn-primary" @click="showInviteModal = true">
        <span class="icon">➕</span> Generate Device Invite
      </button>
    </div>

    <!-- Tabs -->
    <div class="tabs">
      <button :class="['tab', { active: activeTab === 'devices' }]" @click="activeTab = 'devices'">
        <span class="icon">📱</span> Devices
      </button>
      <button :class="['tab', { active: activeTab === 'invites' }]" @click="activeTab = 'invites'">
        <span class="icon">🎫</span> Invites
      </button>
    </div>

    <!-- Devices Tab -->
    <div v-if="activeTab === 'devices'" class="devices-tab">
      <div v-if="loading" class="loading-state text-base-content/70">Loading devices...</div>
      <div v-else-if="error" class="error text-error">{{ error }}</div>
      <div v-else>
        <div class="devices-grid">
          <div
            v-for="device in devices"
            :key="device.id"
            class="device-card"
            :class="{ online: device.is_online }"
          >
            <div class="device-header">
              <div class="device-status">
                <span class="status-dot" :class="{ online: device.is_online }"></span>
                <span class="status-text text-base-content/70">
                  {{ device.is_online ? 'Online' : 'Offline' }}
                </span>
              </div>
              <span class="device-kind-badge badge badge-info">{{ device.roles.join(', ') }}</span>
            </div>

            <h3 class="device-name">{{ device.name }}</h3>

            <div class="device-details">
              <div class="detail-row">
                <span class="label">MAC Address:</span>
                <span class="value">{{ device.mac_address || 'N/A' }}</span>
              </div>
              <div class="detail-row">
                <span class="label">Platform:</span>
                <span class="value">{{ device.platform || 'N/A' }}</span>
              </div>
              <div class="detail-row">
                <span class="label">Version:</span>
                <span class="value">{{ device.software_version || 'N/A' }}</span>
              </div>
              <div class="detail-row">
                <span class="label">IPv4:</span>
                <span class="value">{{ device.ipv4_address || 'N/A' }}</span>
              </div>
              <div class="detail-row">
                <span class="label">Uptime:</span>
                <span class="value">{{ formatUptime(device.uptime) }}</span>
              </div>
              <div class="detail-row">
                <span class="label">Last Seen:</span>
                <span class="value">{{ formatLastSeen(device.last_seen_at) }}</span>
              </div>
            </div>

            <div class="device-actions">
              <button class="btn btn-sm btn-secondary" @click="renameDevice(device)">
                ✏️ Rename
              </button>
              <button class="btn btn-sm btn-error" @click="confirmDelete(device)">🗑️ Delete</button>
            </div>
          </div>
        </div>

        <div v-if="devices.length === 0" class="empty-state text-base-content/70">
          <div class="empty-icon">📱</div>
          <h3>No devices registered</h3>
          <p>Generate an invite code to register your first device</p>
        </div>
      </div>
    </div>

    <!-- Invites Tab -->
    <div v-if="activeTab === 'invites'" class="invites-tab">
      <div v-if="loadingInvites" class="loading-state text-base-content/70">Loading invites...</div>
      <div v-else-if="invitesError" class="error text-error">{{ invitesError }}</div>
      <div v-else>
        <table class="invites-table">
          <thead>
            <tr>
              <th>Code</th>
              <th>Status</th>
              <th>Expires</th>
              <th>Used By</th>
              <th>Actions</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="invite in invites" :key="invite.device_code">
              <td>
                <code class="device-code">{{ invite.device_code }}</code>
              </td>
              <td>
                <span class="status-badge" :class="getInviteStatus(invite)">
                  {{ getInviteStatus(invite) }}
                </span>
              </td>
              <td>{{ formatExpiry(invite.expires_at) }}</td>
              <td>
                {{ invite.used_by_device_name || '-' }}
              </td>
              <td>
                <button
                  v-if="!invite.used_at && !isExpired(invite.expires_at)"
                  class="btn btn-sm btn-error"
                  @click="expireInvite(invite.device_code)"
                >
                  Expire
                </button>
              </td>
            </tr>
          </tbody>
        </table>

        <div v-if="invites.length === 0" class="empty-state text-base-content/70">
          <div class="empty-icon">🎫</div>
          <h3>No invite codes</h3>
          <p>Generate an invite code to get started</p>
        </div>
      </div>
    </div>

    <!-- Invite Generation Modal -->
    <ModalShell
      v-if="showInviteModal"
      title="Generate Device Invite"
      size="sm"
      @close="closeInviteModal"
    >
      <div v-if="generatedInvite" class="generated-invite">
        <div class="invite-success">
          <div class="success-icon">✅</div>
          <h4 class="text-success">Invite code generated!</h4>
        </div>

        <div class="invite-code-display bg-base-200 rounded-box">
          <code class="large-code">{{ generatedInvite.device_code }}</code>
        </div>

        <div class="invite-details">
          <p><strong>Expires:</strong> {{ formatExpiry(generatedInvite.expires_at) }}</p>
          <p class="help-text text-base-content/70">
            Use this code with the edge apparatus registration command or web UI
          </p>
        </div>
      </div>

      <div v-else>
        <p>Generate a new device invite code for registering an edge apparatus.</p>
        <p class="help-text text-base-content/70">The code will be valid for 24 hours.</p>
      </div>

      <template #footer>
        <template v-if="generatedInvite">
          <button class="btn btn-secondary" @click="copyInviteCode">📋 Copy Code</button>
          <button class="btn btn-primary" @click="closeInviteModal">Done</button>
        </template>
        <template v-else>
          <button class="btn btn-secondary" @click="closeInviteModal">Cancel</button>
          <button :disabled="generating" class="btn btn-primary" @click="generateInvite">
            {{ generating ? 'Generating...' : 'Generate Invite' }}
          </button>
        </template>
      </template>
    </ModalShell>

    <!-- Rename Modal -->
    <ModalShell v-if="renameModal.show" title="Rename Device" size="sm" @close="closeRenameModal">
      <label for="device-name">Device Name</label>
      <input
        id="device-name"
        v-model="renameModal.newName"
        type="text"
        class="form-input input input-bordered w-full mt-2"
        placeholder="Enter new device name"
        @keyup.enter="submitRename"
      />

      <template #footer>
        <button class="btn btn-secondary" @click="closeRenameModal">Cancel</button>
        <button
          :disabled="!renameModal.newName || renaming"
          class="btn btn-primary"
          @click="submitRename"
        >
          {{ renaming ? 'Renaming...' : 'Rename' }}
        </button>
      </template>
    </ModalShell>

    <!-- Delete Confirmation Modal -->
    <ModalShell v-if="deleteModal.show" title="Delete Device" size="sm" @close="closeDeleteModal">
      <div class="warning-box rounded bg-warning/10 border-l-4 border-l-warning">
        <span class="warning-icon">⚠️</span>
        <div>
          <p>
            <strong>Are you sure you want to delete "{{ deleteModal.device?.name }}"?</strong>
          </p>
          <p>The device will be disconnected and will need to be re-registered to reconnect.</p>
        </div>
      </div>

      <template #footer>
        <button class="btn btn-secondary" @click="closeDeleteModal">Cancel</button>
        <button :disabled="deleting" class="btn btn-error" @click="submitDelete">
          {{ deleting ? 'Deleting...' : 'Delete Device' }}
        </button>
      </template>
    </ModalShell>
  </div>
</template>

<script setup lang="ts">
import { ref, onMounted } from 'vue'
import { apiClient } from '@/utils/api'
import ModalShell from './ModalShell.vue'

// Type definitions
interface Device {
  id: string
  name: string
  // #101: the device's declared roles (was the single `kind`).
  roles: string[]
  mac_address: string | null
  platform: string | null
  software_version: string | null
  ipv4_address: string | null
  ipv6_address: string | null
  uptime: number
  last_seen_at: string | null
  is_online: boolean
}

interface Invite {
  device_code: string
  expires_at: string
  used_at: string | null
  used_by_device_name: string | null
}

interface GeneratedInvite {
  device_code: string
  expires_at: string
}

interface RenameModal {
  show: boolean
  device: Device | null
  newName: string
}

interface DeleteModal {
  show: boolean
  device: Device | null
}

// State
const activeTab = ref<'devices' | 'invites'>('devices')
const loading = ref(false)
const error = ref<string | null>(null)
const devices = ref<Device[]>([])

const loadingInvites = ref(false)
const invitesError = ref<string | null>(null)
const invites = ref<Invite[]>([])

const showInviteModal = ref(false)
const generating = ref(false)
const generatedInvite = ref<GeneratedInvite | null>(null)

const renameModal = ref<RenameModal>({
  show: false,
  device: null,
  newName: '',
})
const renaming = ref(false)

const deleteModal = ref<DeleteModal>({
  show: false,
  device: null,
})
const deleting = ref(false)

// Functions
const loadDevices = async () => {
  loading.value = true
  error.value = null
  try {
    const response = await apiClient.raw.get('/admin/devices')
    devices.value = response.data.data || []
  } catch (err: any) {
    error.value = 'Failed to load devices: ' + err.message
  } finally {
    loading.value = false
  }
}

const loadInvites = async () => {
  loadingInvites.value = true
  invitesError.value = null
  try {
    const response = await apiClient.raw.get('/admin/devices/invites')
    invites.value = response.data.data || []
  } catch (err: any) {
    invitesError.value = 'Failed to load invites: ' + err.message
  } finally {
    loadingInvites.value = false
  }
}

const generateInvite = async () => {
  generating.value = true
  try {
    const response = await apiClient.raw.post('/admin/devices/invite', {})
    generatedInvite.value = response.data.data
    void loadInvites() // Refresh invites list
  } catch (err: any) {
    alert('Failed to generate invite: ' + err.message)
  } finally {
    generating.value = false
  }
}

const copyInviteCode = async () => {
  if (!generatedInvite.value) return
  const code = generatedInvite.value.device_code
  try {
    await navigator.clipboard.writeText(code)
    alert('Invite code copied to clipboard!')
  } catch (error) {
    // writeText rejects on an insecure origin, a denied permission, or a
    // browser without the API. This previously ran unawaited with the success
    // alert underneath it unconditionally, so a failed copy still said
    // "copied" -- and the admin walked away with a code they could not paste.
    console.error('Could not copy the invite code:', error)
    alert(`Could not copy automatically. The invite code is: ${code}`)
  }
}

const closeInviteModal = () => {
  showInviteModal.value = false
  generatedInvite.value = null
}

const expireInvite = async (code: string) => {
  if (!confirm('Are you sure you want to expire this invite code?')) return

  try {
    await apiClient.raw.delete(`/admin/devices/invites/${code}`)
    void loadInvites() // Refresh list
  } catch (err: any) {
    alert('Failed to expire invite: ' + err.message)
  }
}

const renameDevice = (device: Device) => {
  renameModal.value = {
    show: true,
    device,
    newName: device.name,
  }
}

const closeRenameModal = () => {
  renameModal.value = {
    show: false,
    device: null,
    newName: '',
  }
}

const submitRename = async () => {
  if (!renameModal.value.device) return

  renaming.value = true
  try {
    await apiClient.raw.patch(`/admin/devices/${renameModal.value.device.id}/name`, {
      name: renameModal.value.newName,
    })
    void loadDevices() // Refresh devices
    closeRenameModal()
  } catch (err: any) {
    alert('Failed to rename device: ' + err.message)
  } finally {
    renaming.value = false
  }
}

const confirmDelete = (device: Device) => {
  deleteModal.value = {
    show: true,
    device,
  }
}

const closeDeleteModal = () => {
  deleteModal.value = {
    show: false,
    device: null,
  }
}

const submitDelete = async () => {
  if (!deleteModal.value.device) return

  deleting.value = true
  try {
    await apiClient.raw.delete(`/admin/devices/${deleteModal.value.device.id}`)
    void loadDevices() // Refresh devices
    closeDeleteModal()
  } catch (err: any) {
    alert('Failed to delete device: ' + err.message)
  } finally {
    deleting.value = false
  }
}

const formatUptime = (seconds: number): string => {
  if (!seconds) return 'N/A'
  const days = Math.floor(seconds / 86400)
  const hours = Math.floor((seconds % 86400) / 3600)
  const minutes = Math.floor((seconds % 3600) / 60)

  if (days > 0) return `${days}d ${hours}h`
  if (hours > 0) return `${hours}h ${minutes}m`
  return `${minutes}m`
}

const formatLastSeen = (timestamp: string | null): string => {
  if (!timestamp) return 'Never'
  const date = new Date(timestamp)
  const now = new Date()
  const diffMs = now.getTime() - date.getTime()
  const diffMins = Math.floor(diffMs / 60000)

  if (diffMins < 1) return 'Just now'
  if (diffMins < 60) return `${diffMins} minutes ago`
  const diffHours = Math.floor(diffMins / 60)
  if (diffHours < 24) return `${diffHours} hours ago`
  const diffDays = Math.floor(diffHours / 24)
  return `${diffDays} days ago`
}

const formatExpiry = (timestamp: string): string => {
  const date = new Date(timestamp)
  return date.toLocaleString()
}

const isExpired = (timestamp: string): boolean => {
  return new Date(timestamp) < new Date()
}

const getInviteStatus = (invite: Invite): 'used' | 'expired' | 'active' => {
  if (invite.used_at) return 'used'
  if (isExpired(invite.expires_at)) return 'expired'
  return 'active'
}

// Lifecycle
onMounted(() => {
  void loadDevices()
  void loadInvites()
})
</script>

<style scoped>
.device-management {
  padding: 20px;
  max-width: 1400px;
  margin: 0 auto;
}

.header-section {
  display: flex;
  justify-content: space-between;
  align-items: center;
  margin-bottom: 30px;
}

h2 {
  margin: 0;
  font-size: 28px;
}

.tabs {
  display: flex;
  gap: 10px;
  margin-bottom: 30px;
  @apply border-b-2 border-b-base-300;
}

.tab {
  padding: 12px 24px;
  background: none;
  border: none;
  border-bottom: 3px solid transparent;
  cursor: pointer;
  font-size: 16px;
  transition: all 0.2s;
  @apply text-base-content/70;
}

.tab:hover {
  @apply text-base-content;
}

.tab.active {
  @apply text-primary border-b-primary;
}

.icon {
  margin-right: 8px;
}

.loading-state,
.error {
  text-align: center;
  padding: 40px;
  font-size: 16px;
}

.devices-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(320px, 1fr));
  gap: 20px;
}

.device-card {
  border-radius: 8px;
  padding: 20px;
  transition: all 0.2s;
  @apply bg-base-100 border-2 border-base-300;
}

.device-card.online {
  @apply border-success;
}

.device-card:hover {
  @apply shadow-md;
}

.device-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
  margin-bottom: 12px;
}

.device-status {
  display: flex;
  align-items: center;
  gap: 6px;
}

.status-dot {
  width: 10px;
  height: 10px;
  border-radius: 50%;
  @apply bg-neutral;
}

.status-dot.online {
  animation: pulse 2s infinite;
  @apply bg-success;
}

@keyframes pulse {
  0%,
  100% {
    opacity: 1;
  }
  50% {
    opacity: 0.5;
  }
}

.status-text {
  font-size: 13px;
}

.device-name {
  margin: 0 0 16px;
  font-size: 20px;
}

.device-details {
  margin-bottom: 16px;
}

.detail-row {
  display: flex;
  justify-content: space-between;
  padding: 6px 0;
  font-size: 14px;
}

.detail-row .label {
  @apply text-base-content/70;
}

.detail-row .value {
  font-weight: 500;
}

.device-actions {
  display: flex;
  gap: 8px;
}

.invites-table {
  width: 100%;
  border-collapse: collapse;
  @apply bg-base-100;
}

.invites-table th,
.invites-table td {
  padding: 12px;
  text-align: left;
  @apply border-b border-b-base-300;
}

.invites-table th {
  font-weight: 600;
  @apply bg-base-200 text-base-content/70;
}

.device-code {
  padding: 4px 8px;
  border-radius: 4px;
  font-family: monospace;
  font-size: 14px;
  @apply bg-base-200;
}

.large-code {
  font-size: 24px;
  padding: 16px;
}

.status-badge {
  padding: 4px 12px;
  border-radius: 12px;
  font-size: 12px;
  font-weight: 500;
}

/* An invite's state, in the theme's status colours. The class is
   getInviteStatus's. */
.status-badge.active {
  @apply bg-success text-success-content;
}

.status-badge.used {
  @apply bg-info text-info-content;
}

.status-badge.expired {
  @apply bg-error text-error-content;
}

.empty-state {
  text-align: center;
  padding: 60px 20px;
}

.empty-icon {
  font-size: 64px;
  margin-bottom: 16px;
}

.generated-invite {
  text-align: center;
}

.invite-success {
  margin-bottom: 24px;
}

.success-icon {
  font-size: 48px;
  margin-bottom: 12px;
}

.invite-success h4 {
  margin: 0;
  font-size: 20px;
}

.invite-code-display {
  padding: 20px;
  margin: 20px 0;
}

.invite-details {
  margin: 20px 0;
}

.help-text {
  font-size: 14px;
  margin-top: 8px;
}

.warning-box {
  display: flex;
  gap: 12px;
  padding: 16px;
}

.warning-icon {
  font-size: 24px;
}

.warning-box p {
  margin: 4px 0;
}
</style>
