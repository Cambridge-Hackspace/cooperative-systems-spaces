<template>
  <div class="space-y-4">
    <!-- Search and Filter Controls -->
    <div class="flex flex-col sm:flex-row gap-4 items-start sm:items-center justify-between">
      <div class="form-control w-full sm:w-auto">
        <label class="label">
          <span class="label-text">Search users</span>
        </label>
        <div class="input-group">
          <input
            v-model="searchQuery"
            type="text"
            placeholder="Search by name, username, or email..."
            class="input input-bordered w-full sm:w-80"
          />
          <button v-if="searchQuery" class="btn btn-square" @click="clearSearch">
            <svg class="w-4 h-4" fill="none" stroke="currentColor" viewBox="0 0 24 24">
              <path
                stroke-linecap="round"
                stroke-linejoin="round"
                stroke-width="2"
                d="M6 18L18 6M6 6l12 12"
              />
            </svg>
          </button>
          <button v-else class="btn btn-square">
            <svg class="w-4 h-4" fill="none" stroke="currentColor" viewBox="0 0 24 24">
              <path
                stroke-linecap="round"
                stroke-linejoin="round"
                stroke-width="2"
                d="M21 21l-6-6m2-5a7 7 0 11-14 0 7 7 0 0114 0z"
              />
            </svg>
          </button>
        </div>
      </div>

      <div class="stats shadow">
        <div class="stat">
          <div class="stat-title">Total Users</div>
          <div class="stat-value text-primary">{{ totalUsers }}</div>
        </div>
      </div>
    </div>

    <!-- Loading State -->
    <div v-if="isLoading" class="flex justify-center py-8">
      <span class="loading loading-spinner loading-lg"></span>
    </div>

    <!-- Error State -->
    <div v-else-if="error" class="alert alert-error">
      <svg class="w-6 h-6" fill="none" stroke="currentColor" viewBox="0 0 24 24">
        <path
          stroke-linecap="round"
          stroke-linejoin="round"
          stroke-width="2"
          d="M12 8v4m0 4h.01M21 12a9 9 0 11-18 0 9 9 0 0118 0z"
        />
      </svg>
      <div>
        <h3 class="font-bold">Error loading roster</h3>
        <div class="text-xs">{{ error }}</div>
      </div>
      <button class="btn btn-sm" @click="fetchUsers">Retry</button>
    </div>

    <!-- Users Table -->
    <div v-else-if="visibleUsers.length > 0" class="card bg-base-100 shadow-xl">
      <div class="overflow-x-auto">
        <table class="table table-zebra">
          <thead>
            <tr>
              <th>User</th>
              <th>Email</th>
              <th>Role</th>
              <th>Status</th>
              <th>MFA</th>
              <th>Member Since</th>
              <th class="text-center">Actions</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="user in visibleUsers" :key="user.id">
              <!-- User Info -->
              <td>
                <div class="flex items-center space-x-3">
                  <div class="avatar placeholder">
                    <div class="bg-neutral-focus text-neutral-content rounded-full w-12">
                      <span class="text-xl">{{ getUserInitials(user) }}</span>
                    </div>
                  </div>
                  <div>
                    <div class="font-bold">{{ user.full_name }}</div>
                    <div class="text-sm opacity-50">@{{ user.username }}</div>
                    <!-- #274. In the first column so it is reachable on a phone
                         without scrolling the table sideways. -->
                    <button
                      v-if="canManageMembership"
                      class="btn btn-ghost btn-xs px-0 underline"
                      title="Membership: plan, dues override, what they owe"
                      :data-manage-membership="user.id"
                      @click="membershipTarget = user"
                    >
                      Membership
                    </button>
                  </div>
                </div>
              </td>

              <!-- Email -->
              <td>
                <span class="text-sm">{{ user.email }}</span>
              </td>

              <!-- Role -->
              <td>
                <div v-if="editingUser === user.id" class="form-control w-32">
                  <select
                    v-model="editingRole"
                    class="select select-bordered select-sm"
                    :disabled="isUpdatingRole"
                    @change="updateUserRole(user.id, editingRole)"
                  >
                    <option v-for="role in availableRoles" :key="role.value" :value="role.value">
                      {{ role.label }}
                    </option>
                  </select>
                </div>
                <div v-else class="flex items-center space-x-2">
                  <span class="badge" :class="getRoleBadgeClass(user.role)">
                    {{ getRoleLabel(user.role) }}
                  </span>
                  <button
                    v-if="canEditRoles && user.id !== authStore.user?.id"
                    class="btn btn-ghost btn-xs"
                    title="Edit role"
                    @click.stop="startEditingRole(user)"
                  >
                    <svg class="w-4 h-4" fill="none" stroke="currentColor" viewBox="0 0 24 24">
                      <path
                        stroke-linecap="round"
                        stroke-linejoin="round"
                        stroke-width="2"
                        d="M11 5H6a2 2 0 00-2 2v11a2 2 0 002 2h11a2 2 0 002-2v-5m-1.414-9.414a2 2 0 112.828 2.828L11.828 15H9v-2.828l8.586-8.586z"
                      />
                    </svg>
                  </button>
                  <button
                    v-if="canEditRoles && user.id !== authStore.user?.id"
                    class="btn btn-ghost btn-xs"
                    title="Manage roles"
                    @click.stop="openManageRoles(user)"
                  >
                    +roles
                  </button>
                </div>
                <div
                  v-if="managingRolesFor === user.id"
                  class="mt-2 p-2 border border-base-300 rounded-lg bg-base-200 space-y-2"
                >
                  <div class="text-xs opacity-70">
                    Assign or remove additional roles (beyond the primary role above).
                  </div>
                  <div class="flex flex-wrap items-center gap-1">
                    <span v-if="assignedRoles.length === 0" class="text-xs opacity-60">
                      No additional roles assigned.
                    </span>
                    <span
                      v-for="ar in assignedRoles"
                      :key="ar.id"
                      class="badge badge-outline badge-sm gap-1"
                      :data-role="ar.name"
                    >
                      {{ ar.name }}
                      <span
                        v-if="ar.by_plan"
                        class="opacity-60 role-by-plan"
                        title="Granted by their membership plan; it goes when the plan stops granting it"
                      >
                        (plan)
                      </span>
                      <button
                        v-if="ar.by_hand"
                        class="btn btn-ghost btn-xs px-1"
                        :disabled="roleActionBusy"
                        title="Remove this role"
                        @click="removeRoleFromUser(user, ar.id)"
                      >
                        &times;
                      </button>
                    </span>
                  </div>
                  <div class="flex flex-wrap items-center gap-2">
                    <select v-model="manageRoleChoice" class="select select-bordered select-xs">
                      <option v-for="r in catalogRoles" :key="r.id" :value="r.id">
                        {{ r.name }}
                      </option>
                    </select>
                    <button
                      class="btn btn-xs btn-primary"
                      :disabled="roleActionBusy || !manageRoleChoice"
                      @click="assignRole(user)"
                    >
                      Add
                    </button>
                    <button
                      class="btn btn-xs"
                      :disabled="roleActionBusy || !manageRoleChoice"
                      @click="removeRoleFromUser(user)"
                    >
                      Remove
                    </button>
                    <button class="btn btn-xs btn-ghost" @click="managingRolesFor = null">
                      Close
                    </button>
                  </div>
                </div>
              </td>

              <!-- Status -->
              <td>
                <div class="flex items-center space-x-2">
                  <span class="badge" :class="user.is_active ? 'badge-success' : 'badge-error'">
                    {{ user.is_active ? 'Active' : 'Inactive' }}
                  </span>
                  <button
                    v-if="canToggleStatus(user)"
                    class="btn btn-ghost btn-xs"
                    :disabled="isUpdatingStatus"
                    :title="user.is_active ? 'Deactivate user' : 'Activate user'"
                    @click="toggleUserStatus(user)"
                  >
                    <svg
                      v-if="user.is_active"
                      class="w-4 h-4"
                      fill="none"
                      stroke="currentColor"
                      viewBox="0 0 24 24"
                    >
                      <path
                        stroke-linecap="round"
                        stroke-linejoin="round"
                        stroke-width="2"
                        d="M18.364 18.364A9 9 0 005.636 5.636m12.728 12.728L5.636 5.636m12.728 12.728L18.364 5.636M5.636 18.364l12.728-12.728"
                      />
                    </svg>
                    <svg
                      v-else
                      class="w-4 h-4"
                      fill="none"
                      stroke="currentColor"
                      viewBox="0 0 24 24"
                    >
                      <path
                        stroke-linecap="round"
                        stroke-linejoin="round"
                        stroke-width="2"
                        d="M9 12l2 2 4-4m6 2a9 9 0 11-18 0 9 9 0 0118 0z"
                      />
                    </svg>
                  </button>
                </div>
              </td>

              <!-- MFA -->
              <td>
                <div class="flex items-center gap-2">
                  <span
                    class="badge badge-sm"
                    :class="user.mfa_enrolled_at ? 'badge-success' : 'badge-ghost'"
                  >
                    {{ user.mfa_enrolled_at ? 'Enrolled' : '—' }}
                  </span>
                  <button
                    v-if="canResetMfa && user.mfa_enrolled_at"
                    class="btn btn-ghost btn-xs"
                    title="Manage MFA (remove one factor, or reset everything)"
                    :data-manage-mfa="user.id"
                    @click="mfaTarget = user"
                  >
                    <span>Manage</span>
                  </button>
                </div>
              </td>

              <!-- Member Since -->
              <td>
                <span class="text-sm">{{ formatDate(user.created_at) }}</span>
              </td>

              <!-- Actions -->
              <td class="text-center">
                <div class="dropdown dropdown-end">
                  <label tabindex="0" class="btn btn-ghost btn-xs">
                    <svg class="w-4 h-4" fill="none" stroke="currentColor" viewBox="0 0 24 24">
                      <path
                        stroke-linecap="round"
                        stroke-linejoin="round"
                        stroke-width="2"
                        d="M12 5v.01M12 12v.01M12 19v.01M12 6a1 1 0 110-2 1 1 0 010 2zm0 7a1 1 0 110-2 1 1 0 010 2zm0 7a1 1 0 110-2 1 1 0 010 2z"
                      />
                    </svg>
                  </label>
                  <ul
                    tabindex="0"
                    class="dropdown-content menu p-2 shadow bg-base-100 rounded-box w-52"
                  >
                    <li>
                      <router-link :to="`/users/${user.id}`">
                        <svg class="w-4 h-4" fill="none" stroke="currentColor" viewBox="0 0 24 24">
                          <path
                            stroke-linecap="round"
                            stroke-linejoin="round"
                            stroke-width="2"
                            d="M15 12a3 3 0 11-6 0 3 3 0 016 0z"
                          />
                          <path
                            stroke-linecap="round"
                            stroke-linejoin="round"
                            stroke-width="2"
                            d="M2.458 12C3.732 7.943 7.523 5 12 5c4.478 0 8.268 2.943 9.542 7-1.274 4.057-5.064 7-9.542 7-4.477 0-8.268-2.943-9.542-7z"
                          />
                        </svg>
                        View Profile
                      </router-link>
                    </li>
                    <li v-if="canManageCards">
                      <a href="#" :data-manage-cards="user.id" @click.prevent="cardsTarget = user">
                        Manage access cards
                      </a>
                    </li>
                    <li v-if="user.id !== authStore.user?.id">
                      <a href="#" :data-merge-user="user.id" @click.prevent="openMerge(user)">
                        Merge into…
                      </a>
                    </li>
                  </ul>
                </div>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>

    <!-- Access cards (moved here from the retired Users page) -->
    <dialog v-if="cardsTarget" class="modal modal-open" data-testid="cards-modal">
      <div class="modal-box max-w-2xl">
        <h3 class="font-bold text-lg mb-1">Access cards</h3>
        <p class="text-sm text-base-content/60 mb-4">
          {{ cardsTarget.full_name }} ({{ cardsTarget.username }})
        </p>
        <AccessCardManagement :user-id="cardsTarget.id" />
        <div class="modal-action">
          <button class="btn" @click="cardsTarget = null">Close</button>
        </div>
      </div>
      <form method="dialog" class="modal-backdrop" @click="cardsTarget = null">
        <button>close</button>
      </form>
    </dialog>

    <MemberMembershipModal
      v-if="membershipTarget"
      :user-id="membershipTarget.id"
      :username="membershipTarget.username"
      @close="membershipTarget = null"
    />

    <UserMfaModal
      v-if="mfaTarget"
      :user-id="mfaTarget.id"
      :username="mfaTarget.username"
      @close="mfaTarget = null"
      @changed="onMfaChanged"
    />

    <UserMergeModal
      v-if="mergeTarget"
      :absorbed="mergeTarget"
      :candidates="users"
      @close="mergeTarget = null"
      @merged="onMerged"
    />

    <!-- Empty State -->
    <div v-else-if="!isLoading" class="text-center py-12">
      <div class="text-6xl mb-4">👥</div>
      <h3 class="text-lg font-medium mb-2">No users found</h3>
      <p class="text-base-content/70">
        {{ searchQuery ? 'No users match your search criteria.' : 'No users are registered yet.' }}
      </p>
    </div>

    <!-- Pagination -->
    <div v-if="totalPages > 1" class="flex justify-center">
      <div class="btn-group">
        <button
          class="btn"
          :class="{ 'btn-disabled': currentPage === 1 }"
          :disabled="currentPage === 1"
          @click="goToPage(currentPage - 1)"
        >
          «
        </button>

        <template v-for="page in visiblePages" :key="page">
          <button v-if="page === '...'" class="btn btn-disabled">...</button>
          <button
            v-else
            class="btn"
            :class="{ 'btn-active': page === currentPage }"
            @click="goToPage(page as number)"
          >
            {{ page }}
          </button>
        </template>

        <button
          class="btn"
          :class="{ 'btn-disabled': currentPage === totalPages }"
          :disabled="currentPage === totalPages"
          @click="goToPage(currentPage + 1)"
        >
          »
        </button>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { ref, computed, onMounted } from 'vue'
import { useAuthStore } from '@/stores/auth'
import { rbacApi, userApi } from '@/utils/api'
import type { User, UserRole, RbacRole, AssignedUserRole, MergeOutcome } from '@/types'
import UserMergeModal from '@/components/UserMergeModal.vue'
import UserMfaModal from '@/components/UserMfaModal.vue'
import MemberMembershipModal from '@/components/MemberMembershipModal.vue'
import AccessCardManagement from '@/components/AccessCardManagement.vue'
import { useConfigStore } from '@/stores/config'
import { useTiersStore } from '@/stores/tiers'

// Props and Emits
const emit = defineEmits<{
  userUpdated: [user: User]
  error: [message: string]
}>()

// Store
const authStore = useAuthStore()

// Reactive state
const users = ref<User[]>([])
/** The account being merged away (#118), while the merge dialog is open. */
const mergeTarget = ref<User | null>(null)
/** The account whose second factors are being managed (#151). */
const mfaTarget = ref<User | null>(null)

function onMfaChanged(enrolled: boolean) {
  if (!mfaTarget.value) return
  mfaTarget.value.mfa_enrolled_at = enrolled ? (mfaTarget.value.mfa_enrolled_at ?? 'x') : null
  emit('userUpdated', mfaTarget.value)
}

function openMerge(user: User) {
  mergeTarget.value = user
}

async function onMerged(outcome: MergeOutcome) {
  mergeTarget.value = null
  await fetchUsers()
  const survivor = users.value.find((u) => u.id === outcome.survivor_id)
  if (survivor) emit('userUpdated', survivor)
}
const isLoading = ref(false)
const error = ref<string | null>(null)
const searchQuery = ref('')
const currentPage = ref(1)
const totalUsers = ref(0)
const totalPages = ref(1)

// Role editing state
const editingUser = ref<string | null>(null)
const editingRole = ref<UserRole | null>(null)
const isUpdatingRole = ref(false)
const isUpdatingStatus = ref(false)

// Multi-role management (#65): assign/remove additional roles beyond the primary.
// The roster API returns only the primary role, so the catalog is loaded lazily
// when a manage panel is first opened; a user's current additional assignments
// are not listed here (a follow-up endpoint would show them).
const managingRolesFor = ref<string | null>(null)
const catalogRoles = ref<RbacRole[]>([])
const catalogLoaded = ref(false)
const manageRoleChoice = ref<string>('')
const roleActionBusy = ref(false)
// The roles the currently-managed user holds (GET /admin/users/{id}/roles, #74).
const assignedRoles = ref<AssignedUserRole[]>([])

// The tiers a primary role is picked from, as the server lists them (#301).
const tiersStore = useTiersStore()
const availableRoles = computed(() => tiersStore.options)

// Computed properties
const canEditRoles = computed(() => authStore.isAdmin)
const canToggleUserStatus = computed(() => authStore.isAdmin)
const canResetMfa = computed(() => authStore.isAdmin)
// Access cards: admin-only, because the /cards API is admin-guarded.
const canManageCards = computed(() => authStore.isAdmin)
/** The member whose access cards are being managed, while that dialog is open. */
const cardsTarget = ref<User | null>(null)

// #274: an admin opens a member's membership (plan, override, what they owe)
// from their row, where the membership module is switched on.
const configStore = useConfigStore()
const membershipTarget = ref<User | null>(null)
const canManageMembership = computed(() => authStore.isAdmin && configStore.membershipEnabled())

// MFA reset state

// Pagination helpers
const visiblePages = computed(() => {
  const pages: (number | string)[] = []
  const total = totalPages.value
  const current = currentPage.value

  if (total <= 7) {
    for (let i = 1; i <= total; i++) {
      pages.push(i)
    }
  } else {
    pages.push(1)

    if (current > 4) {
      pages.push('...')
    }

    const start = Math.max(2, current - 1)
    const end = Math.min(total - 1, current + 1)

    for (let i = start; i <= end; i++) {
      pages.push(i)
    }

    if (current < total - 3) {
      pages.push('...')
    }

    pages.push(total)
  }

  return pages
})

// Methods
const fetchUsers = async () => {
  isLoading.value = true
  error.value = null

  try {
    const response = await userApi.getAllUsers()

    if (response.success && response.data) {
      users.value = response.data.items
      totalUsers.value = response.data.total
      totalPages.value = response.data.total_pages
    } else {
      error.value = response.error || 'Failed to load users'
      emit('error', error.value || 'Failed to load users')
    }
  } catch (err: any) {
    error.value = err.response?.data?.error || 'Network error loading users'
    emit('error', error.value || 'Network error loading users')
  } finally {
    isLoading.value = false
  }
}

// #281: the roster arrives whole (GET /admin/roster takes no query), so the
// search narrows it here. It used to refetch the same unfiltered list on every
// keystroke and render `users` as received, so the box never filtered anything.
const visibleUsers = computed(() => {
  const q = searchQuery.value.trim().toLowerCase()
  if (!q) return users.value
  return users.value.filter((u) =>
    [u.full_name, u.username, u.email].some((field) => (field ?? '').toLowerCase().includes(q))
  )
})

const clearSearch = () => {
  searchQuery.value = ''
}

const goToPage = (page: number) => {
  if (page >= 1 && page <= totalPages.value) {
    currentPage.value = page
    void fetchUsers()
  }
}

const canToggleStatus = (user: User): boolean => {
  if (!canToggleUserStatus.value) return false
  if (String(user.id) === String(authStore.user?.id)) return false // Can't deactivate self
  return true
}

const loadAssignedRoles = async (userId: string) => {
  const res = await rbacApi.listUserRoles(userId)
  if (res.success && res.data) {
    assignedRoles.value = res.data
  } else {
    emit('error', res.error || 'Failed to load the user’s roles')
  }
}

const openManageRoles = async (user: User) => {
  managingRolesFor.value = user.id
  assignedRoles.value = []
  if (!catalogLoaded.value) {
    const res = await rbacApi.config()
    if (res.success && res.data) {
      catalogRoles.value = [...res.data.roles].sort((a, b) => a.level - b.level)
      catalogLoaded.value = true
      if (!manageRoleChoice.value && catalogRoles.value.length > 0) {
        manageRoleChoice.value = catalogRoles.value[0].id
      }
    } else {
      emit('error', res.error || 'Failed to load roles')
    }
  }
  await loadAssignedRoles(user.id)
}

const assignRole = async (user: User) => {
  if (!manageRoleChoice.value) return
  roleActionBusy.value = true
  const res = await rbacApi.assignUserRole(user.id, manageRoleChoice.value)
  if (!res.success) {
    emit('error', res.error || 'Failed to assign role')
  } else {
    await loadAssignedRoles(user.id)
  }
  roleActionBusy.value = false
}

const removeRoleFromUser = async (user: User, roleId?: string) => {
  const target = roleId ?? manageRoleChoice.value
  if (!target) return
  roleActionBusy.value = true
  const res = await rbacApi.unassignUserRole(user.id, target)
  if (!res.success) {
    emit('error', res.error || 'Failed to remove role')
  } else {
    await loadAssignedRoles(user.id)
  }
  roleActionBusy.value = false
}

const startEditingRole = (user: User) => {
  editingUser.value = user.id
  editingRole.value = user.role
}

const cancelEditingRole = () => {
  editingUser.value = null
  editingRole.value = null
}

const updateUserRole = async (userId: string, newRole: UserRole | null) => {
  if (!newRole) return

  isUpdatingRole.value = true
  try {
    const response = await userApi.updateUserRole(userId, newRole)

    if (response.success && response.data) {
      const userIndex = users.value.findIndex((u) => u.id === userId)
      if (userIndex !== -1) {
        users.value[userIndex] = response.data
        emit('userUpdated', response.data)
      }
      cancelEditingRole()
    } else {
      // Emitted, not assigned to `error`. That ref is the *load* error state and
      // the template renders it in place of the table -- so writing an action
      // failure into it replaced the whole roster with a banner, losing every
      // row because one update was refused. The parent already receives this
      // and puts it somewhere the user is looking.
      emit('error', response.error || 'Failed to update user role')
    }
  } catch (err: any) {
    emit('error', err.response?.data?.error || 'Network error updating user role')
  } finally {
    isUpdatingRole.value = false
  }
}

const toggleUserStatus = async (user: User) => {
  isUpdatingStatus.value = true
  try {
    const response = user.is_active
      ? await userApi.deactivateUser(user.id)
      : await userApi.activateUser(user.id)

    if (response.success && response.data) {
      const userIndex = users.value.findIndex((u) => u.id === user.id)
      if (userIndex !== -1) {
        users.value[userIndex] = response.data
        emit('userUpdated', response.data)
      }
    } else {
      // See updateUserRole: `error` is the load channel and replaces the table.
      emit('error', response.error || 'Failed to update user status')
    }
  } catch (err: any) {
    emit('error', err.response?.data?.error || 'Network error updating user status')
  } finally {
    isUpdatingStatus.value = false
  }
}

// Helper methods
const getUserInitials = (user: User): string => {
  const names = user.full_name.trim().split(' ')
  if (names.length === 1) {
    return names[0].charAt(0).toUpperCase()
  }
  return (names[0].charAt(0) + names[names.length - 1].charAt(0)).toUpperCase()
}

const getRoleLabel = (role: UserRole): string => tiersStore.label(role)

const getRoleBadgeClass = (role: UserRole): string => tiersStore.badgeClass(role)

const formatDate = (dateString: string): string => {
  return new Date(dateString).toLocaleDateString('en-US', {
    year: 'numeric',
    month: 'short',
    day: 'numeric',
  })
}

// Lifecycle
onMounted(() => {
  void fetchUsers()
  void tiersStore.load()
})

// Handle clicking outside to cancel editing
const handleClickOutside = (event: Event) => {
  if (editingUser.value && !(event.target as Element).closest('.form-control')) {
    cancelEditingRole()
  }
}

onMounted(() => {
  document.addEventListener('click', handleClickOutside)
})

// `<script setup>` exposes nothing to a template ref by default, so
// RosterView's `rosterTable.value.fetchUsers()` was `undefined` at runtime --
// its refresh button called a function that did not exist. The call site had
// an `as any` cast on it, which silenced the type error and left the runtime
// failure to be swallowed by the surrounding try/catch.
//
// Found when the lint upgrade's no-unnecessary-type-assertion rule removed
// that cast and the type-check finally said what had always been true.
defineExpose({ fetchUsers })
</script>
