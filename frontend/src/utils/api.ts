import axios, { type AxiosResponse, type AxiosError } from 'axios'
import type {
  ApiResponse,
  ProfileResponse,
  UpdateProfileRequest,
  ProfileConfigResponse,
  UpdateProfileConfigRequest,
  User,
  UserRole,
  AuditLog,
  Tool,
  ToolQuery,
  CreateToolRequest,
  UpdateToolRequest,
  ChangeToolStatusRequest,
  ToolStatus,
  ToolEvent,
  TrainingStep,
  CreateTrainingStepRequest,
  UpdateTrainingStepRequest,
  TrainingPrerequisite,
  CreateTrainingPrerequisiteRequest,
  UserTrainingProgress,
  StartTrainingRequest,
  CompleteTrainingRequest,
  TrainingInstructor,
  CertifyInstructorRequest,
  ToolTrainingOverview,
  TrainingQuery,
  SpaceCourseOverview,
} from '@/types'
import { useAuthStore } from '@/stores/auth'

// Create axios instance with default config
const api = axios.create({
  baseURL: '/api',
  timeout: 30000,
  // #135: the session rides an httpOnly cookie the SPA cannot read. `withCredentials`
  // makes the browser attach it to same-origin API calls; there is no Authorization
  // header to inject any more, so the request interceptor no longer sets one.
  withCredentials: true,
  headers: {
    'Content-Type': 'application/json',
  },
})

// Request interceptor. The auth token is no longer carried here (#135) -- it is
// the httpOnly session cookie, attached automatically by the browser. The
// interceptor is kept for its typed error path.
api.interceptors.request.use(
  (config) => {
    return config
  },
  (error: unknown) => {
    // Typed so the rejection reason is visibly an Error rather than `any`.
    // axios always rejects a request interceptor with an AxiosError.
    return Promise.reject(
      error instanceof Error
        ? error
        : new Error(typeof error === 'string' ? error : JSON.stringify(error))
    )
  }
)

// Response interceptor to handle common error cases
api.interceptors.response.use(
  (response: AxiosResponse) => {
    return response
  },
  (error: AxiosError) => {
    const authStore = useAuthStore()

    // Handle 401 unauthorized - clear auth and redirect to login. Fire-and-forget
    // from this synchronous rejection handler: logout is async now (#135, it hits
    // /auth/logout to clear the cookie), and the components handle the redirect.
    if (error.response?.status === 401) {
      void authStore.logout()
    }

    return Promise.reject(error)
  }
)

// API helper functions
/**
 * Turn a rejected request into the envelope the rest of the app expects.
 *
 * Forty-two call sites used to do this inline, and every one read
 * `error.message` -- which for axios is the status restated ("Request failed
 * with status code 409") while the server's own explanation sat unread in
 * `error.response.data.error`. So every component that showed a failure to a
 * user showed the wrong half of it.
 *
 * What this does NOT fix: a caller that never reads `.success` still cannot
 * tell a refusal from a success, because this still resolves. No helper can fix
 * that from here; the components that did it are corrected individually and
 * their specs assert the correction.
 */
export function envelopeError<T>(error: unknown, fallback?: string): ApiResponse<T> {
  const e = error as {
    response?: { data?: { error?: unknown; message?: unknown } }
    message?: unknown
  }
  const fromBody = e?.response?.data?.error ?? e?.response?.data?.message
  const text = (v: unknown): string | null => (typeof v === 'string' && v.trim() !== '' ? v : null)

  const serverSaid = text(fromBody)
  if (serverSaid === null) {
    // Not discarded, just not shown. `e.message` is the only remaining clue to
    // why a request failed with no body, and swallowing it makes a transport
    // failure indistinguishable from a server that answered `{}`.
    console.warn('[api] request failed with no server message:', e?.message ?? e)
  }

  // `e.message` is deliberately NOT a candidate for the returned string, and
  // this is the second time that decision has been made in this function.
  //
  // Every value axios puts there is a developer string: "Request failed with
  // status code 500", "Network Error", "timeout of 10000ms exceeded",
  // "canceled". Showing the first of those to a user is the exact defect this
  // helper was written to remove -- forty-two call sites read `error.message`
  // and rendered the status restated, while the server's own explanation sat
  // unread in `response.data.error`. Keeping it as a *second* choice fixed the
  // common case and left the same class of string reaching users whenever the
  // body was empty.
  //
  // The fallback is written by the caller, at the call site, in the words a
  // user should read ("Failed to load door"). It is the better answer whenever
  // the server has not supplied one, so it wins outright.
  //
  // Caught by tests/e2e/door-checkin.spec.ts on the first run of the browser
  // tier: it asserts a dropped connection shows "Failed to load door", while
  // tests/unit/api-envelope.spec.ts asserted it shows "Network Error". Two of
  // my own tests contradicting each other, for as long as the tier covering
  // the real behavior had never executed.
  // `?? undefined` rather than `?? ''`: an absent `error` lets a caller's own
  // `r.error || 'Failed to load door'` fire, which is the point of the
  // optional parameter. An empty string is truthy-adjacent enough to be a trap
  // and would render a blank alert.
  return { success: false, error: serverSaid ?? fallback ?? undefined }
}

export const apiClient = {
  async get<T>(url: string, params?: any): Promise<ApiResponse<T>> {
    const response = await api.get<ApiResponse<T>>(url, { params })
    return response.data
  },

  async post<T>(url: string, data?: any): Promise<ApiResponse<T>> {
    const response = await api.post<ApiResponse<T>>(url, data)
    return response.data
  },

  async put<T>(url: string, data?: any): Promise<ApiResponse<T>> {
    const response = await api.put<ApiResponse<T>>(url, data)
    return response.data
  },

  async patch<T>(url: string, data?: any): Promise<ApiResponse<T>> {
    const response = await api.patch<ApiResponse<T>>(url, data)
    return response.data
  },

  async delete<T>(url: string): Promise<ApiResponse<T>> {
    const response = await api.delete<ApiResponse<T>>(url)
    return response.data
  },

  // Raw axios instance for direct access if needed
  raw: api,
}

// Profile API functions
export const profileApi = {
  // Get user profile
  getUserProfile(userId: string): Promise<ApiResponse<ProfileResponse>> {
    return apiClient.get(`/profiles/${userId}`)
  },

  // Update user profile
  updateUserProfile(
    userId: string,
    data: UpdateProfileRequest
  ): Promise<ApiResponse<ProfileResponse>> {
    return apiClient.put(`/profiles/${userId}`, data)
  },

  // Get profile configuration (admin only)
  getProfileConfig(): Promise<ApiResponse<ProfileConfigResponse>> {
    return apiClient.get('/profiles/config')
  },

  // Update profile configuration (admin only)
  updateProfileConfig(
    data: UpdateProfileConfigRequest
  ): Promise<ApiResponse<ProfileConfigResponse>> {
    return apiClient.put('/profiles/config', data)
  },
}

// User/Roster API functions
export const userApi = {
  // Get all users for roster (admin only)
  getAllUsers(): Promise<ApiResponse<any>> {
    // Use the admin roster endpoint instead
    return apiClient
      .get('/admin/roster')
      .then((response) => {
        if (response.success && response.data) {
          // Transform the response to match expected paginated format
          const users = Array.isArray(response.data) ? response.data : []
          return {
            success: true,
            data: {
              items: users,
              page: 1,
              per_page: users.length,
              total: users.length,
              total_pages: 1,
            },
          }
        }
        return response
      })
      .catch((error) => {
        console.error('Error fetching roster:', error)
        return envelopeError(error, 'Failed to fetch users')
      })
  },

  // Get users for training purposes (trainers can access)
  getUsersForTraining(toolId?: string): Promise<ApiResponse<any>> {
    // Use the new training-specific roster endpoint that allows trainers to see all users
    const endpoint = toolId ? `/training/roster/${toolId}` : '/training/roster'

    return apiClient
      .get(endpoint)
      .then((response) => {
        if (response.success && response.data) {
          const users = Array.isArray(response.data)
            ? response.data
            : (response.data as any).items || []
          return {
            success: true,
            data: {
              items: users,
              page: 1,
              per_page: users.length,
              total: users.length,
              total_pages: 1,
            },
          }
        }
        return response
      })
      .catch((error) => {
        // If the roster is forbidden for this caller, fall back to the admin
        // roster (admins can always read it).
        if (error.response?.status === 401 || error.response?.status === 403) {
          console.log('Training roster not accessible, trying admin roster')
          return this.getAllUsers()
        }

        console.error('Error fetching users for training:', error)
        return envelopeError(error, 'Failed to fetch users for training')
      })
  },

  // Get training history for a specific tool (trainers and staff can access)
  getTrainingHistory(toolId: string, queryParams?: any): Promise<ApiResponse<any>> {
    return apiClient
      .get(`/training/history/${toolId}`, queryParams)
      .then((response) => {
        if (response.success && response.data) {
          const records = Array.isArray(response.data) ? response.data : []
          return {
            success: true,
            data: records,
          }
        }
        return response
      })
      .catch((error) => {
        console.error('Error fetching training history:', error)
        return envelopeError(error, 'Failed to fetch training history')
      })
  },

  // Get single user
  getUser(userId: string): Promise<ApiResponse<User>> {
    return apiClient.get(`/users/${userId}`)
  },

  // Update user role (admin only) - FIXED endpoint
  updateUserRole(userId: string, role: UserRole): Promise<ApiResponse<User>> {
    return apiClient.put(`/admin/users/${userId}/role`, { role })
  },

  // Update user (admin/staff only)
  updateUser(userId: string, updates: Partial<User>): Promise<ApiResponse<User>> {
    return apiClient.put(`/users/${userId}`, updates)
  },

  // Deactivate user (admin only)
  deactivateUser(userId: string): Promise<ApiResponse<User>> {
    return apiClient.put(`/admin/users/${userId}/deactivate`)
  },

  // Activate user (admin only)
  activateUser(userId: string): Promise<ApiResponse<User>> {
    return apiClient.put(`/admin/users/${userId}/activate`)
  },

  /** Every Stripe customer a user is known by (#150); self or users.manage. */
  listStripeCustomers(userId: string) {
    return apiClient.get<import('@/types').StripeCustomerLink[]>(
      `/users/${userId}/stripe-customers`
    )
  },

  // Change your own password (requires current password)
  changePassword(currentPassword: string, newPassword: string): Promise<ApiResponse<void>> {
    return apiClient.put<void>('/users/me/password', {
      current_password: currentPassword,
      new_password: newPassword,
    })
  },
}

export default apiClient

// Admin API functions
export const adminApi = {
  // Get audit logs (admin only)
  getAuditLogs(
    page: number = 1,
    per_page: number = 50,
    event_type?: string
  ): Promise<ApiResponse<AuditLog[]>> {
    const params: any = { page, per_page }
    if (event_type) params.event_type = event_type

    return apiClient.get<AuditLog[]>('/admin/audit-logs', params).catch((error) => {
      console.error('Error fetching audit logs:', error)
      return { ...envelopeError(error, 'Failed to fetch audit logs'), data: [] }
    })
  },

  /** Wipe every MFA artifact for a user — lockout recovery (admin only). */
  resetUserMfa(userId: string): Promise<ApiResponse<{ user_id: string }>> {
    return apiClient.delete<{ user_id: string }>(`/admin/users/${userId}/mfa`)
  },

  /** What merging `absorbedId` into `survivorId` would do (#118). Changes nothing. */
  previewMerge(survivorId: string, absorbedId: string) {
    return apiClient.post<import('@/types').MergePlan>(`/admin/users/${survivorId}/merge/preview`, {
      absorbed_id: absorbedId,
    })
  },
  /** A user's second factors as an admin sees them (#151): labels and dates only. */
  listUserMfa(userId: string) {
    return apiClient.get<import('@/types').AdminMfaView>(`/admin/users/${userId}/mfa`)
  },
  /** Remove one authenticator app; answers the updated view. */
  removeUserTotp(userId: string, factorId: string) {
    return apiClient.delete<import('@/types').AdminMfaView>(
      `/admin/users/${userId}/mfa/totp/${factorId}`
    )
  },
  /** Remove one security key; answers the updated view. */
  removeUserWebauthn(userId: string, factorId: string) {
    return apiClient.delete<import('@/types').AdminMfaView>(
      `/admin/users/${userId}/mfa/webauthn/${factorId}`
    )
  },

  /** Pairs of accounts that may be one person, with reasons (#38/#118). */
  listDuplicateCandidates() {
    return apiClient.get<import('@/types').DuplicateCandidate[]>('/admin/users/duplicates')
  },
  /** Commit a merge. `acknowledged` must carry every warning code the preview listed. */
  mergeUsers(survivorId: string, absorbedId: string, acknowledged: string[]) {
    return apiClient.post<import('@/types').MergeOutcome>(`/admin/users/${survivorId}/merge`, {
      absorbed_id: absorbedId,
      acknowledged,
    })
  },
}

// Alerts (#87): the audit feed at notice-and-above, permission-gated.
export const alertsApi = {
  list(params: {
    page?: number
    per_page?: number
    min_severity?: string
    category?: string
    acknowledged?: boolean
  }) {
    return apiClient.get<import('@/types').Paginated<import('@/types').Alert>>('/alerts', params)
  },
  summary() {
    return apiClient.get<import('@/types').AlertSummary>('/alerts/summary')
  },
  classification() {
    return apiClient.get<import('@/types').AlertClassification>('/alerts/classification')
  },
  acknowledge(id: string, note?: string) {
    return apiClient.post<import('@/types').Alert>(`/alerts/${id}/acknowledge`, { note })
  },
}

// Home links API (admin CRUD + public list)
export const homeLinksApi = {
  list() {
    return apiClient.get<import('@/types').HomeLink[]>('/admin/home-links')
  },
  get(id: string) {
    return apiClient.get<import('@/types').HomeLink>(`/admin/home-links/${id}`)
  },
  create(body: import('@/types').CreateHomeLinkRequest) {
    return apiClient.post<import('@/types').HomeLink>('/admin/home-links', body)
  },
  update(id: string, body: import('@/types').UpdateHomeLinkRequest) {
    return apiClient.patch<import('@/types').HomeLink>(`/admin/home-links/${id}`, body)
  },
  remove(id: string) {
    return apiClient.delete<void>(`/admin/home-links/${id}`)
  },
  /** No-auth list, audience-filtered server-side based on the caller's bearer (if any). */
  publicList() {
    return apiClient.get<import('@/types').HomeLink[]>('/public/home-links')
  },
}

// RBAC administration API (#65): roles, the permission matrix, inheritance, and
// user role assignment.
/** The tiers, lowest first, with their labels and meaning (#301). */
export const rolesApi = withErrorGuard({
  tiers() {
    return apiClient.get<import('@/types').Tier[]>('/roles/tiers')
  },
})

export const rbacApi = withErrorGuard({
  config() {
    return apiClient.get<import('@/types').RbacConfig>('/admin/rbac')
  },
  createRole(body: import('@/types').CreateRoleRequest) {
    return apiClient.post<import('@/types').RbacRole>('/admin/rbac/roles', body)
  },
  updateRole(id: string, body: import('@/types').UpdateRoleRequest) {
    return apiClient.patch<import('@/types').RbacRole>(`/admin/rbac/roles/${id}`, body)
  },
  removeRole(id: string) {
    return apiClient.delete<void>(`/admin/rbac/roles/${id}`)
  },
  /** Replace a role's direct permission grants with the given set. */
  setPermissions(id: string, permissions: string[]) {
    return apiClient.put<void>(`/admin/rbac/roles/${id}/permissions`, { permissions })
  },
  /** Replace a role's inheritance edges with the given set of role ids. */
  setInheritance(id: string, inherits: string[]) {
    return apiClient.put<void>(`/admin/rbac/roles/${id}/inheritance`, { inherits })
  },
  /** The roles a user currently holds (id + name). */
  listUserRoles(userId: string) {
    return apiClient.get<import('@/types').AssignedUserRole[]>(`/admin/users/${userId}/roles`)
  },
  /** Grant a user an additional role. */
  assignUserRole(userId: string, roleId: string) {
    return apiClient.post<void>(`/admin/users/${userId}/roles`, { role_id: roleId })
  },
  /** Remove a role from a user. */
  unassignUserRole(userId: string, roleId: string) {
    return apiClient.delete<void>(`/admin/users/${userId}/roles/${roleId}`)
  },
})

// Schedules API
export const schedulesApi = {
  list() {
    return apiClient.get<import('@/types').Schedule[]>('/admin/schedules')
  },
  get(id: string) {
    return apiClient.get<import('@/types').Schedule>(`/admin/schedules/${id}`)
  },
  create(body: import('@/types').CreateScheduleRequest) {
    return apiClient.post<import('@/types').Schedule>('/admin/schedules', body)
  },
  update(id: string, body: import('@/types').UpdateScheduleRequest) {
    return apiClient.patch<import('@/types').Schedule>(`/admin/schedules/${id}`, body)
  },
  remove(id: string) {
    return apiClient.delete<void>(`/admin/schedules/${id}`)
  },
  /** No-auth list of schedules marked `is_public`; used by the home page. */
  publicList() {
    return apiClient.get<import('@/types').Schedule[]>('/public/schedules')
  },
}

// Places API
export const placesApi = {
  config() {
    return apiClient.get<import('@/types').PlaceConfig>('/admin/places/config')
  },
  list() {
    return apiClient.get<import('@/types').Place[]>('/admin/places')
  },
  get(id: string) {
    return apiClient.get<import('@/types').PlaceDetail>(`/admin/places/${id}`)
  },
  create(body: import('@/types').CreatePlaceRequest) {
    return apiClient.post<import('@/types').Place>('/admin/places', body)
  },
  update(id: string, body: import('@/types').UpdatePlaceRequest) {
    return apiClient.patch<import('@/types').Place>(`/admin/places/${id}`, body)
  },
  remove(id: string) {
    return apiClient.delete<void>(`/admin/places/${id}`)
  },
  // Member-facing
  memberList() {
    return apiClient.get<import('@/types').Place[]>('/places')
  },
}

// Power topology API (#42): circuits, outlets, receptacles, tool assignment.
// Guarded so every method resolves to an ApiResponse shape rather than throwing.
export const toolModulesApi = withErrorGuard({
  listModules() {
    return apiClient.get<import('@/types').DeviceBinding[]>('/admin/device-bindings')
  },
  createModule(body: import('@/types').CreateDeviceBindingRequest) {
    return apiClient.post<import('@/types').DeviceBinding>('/admin/device-bindings', body)
  },
  removeModule(id: string) {
    return apiClient.delete<{ deleted: boolean }>(`/admin/device-bindings/${id}`)
  },
  state() {
    return apiClient.get<import('@/types').ToolModuleStateSnapshot>('/admin/device-bindings/state')
  },
  listInterlocks() {
    return apiClient.get<import('@/types').ToolInterlock[]>('/admin/tool-interlocks')
  },
  createInterlock(body: import('@/types').CreateToolInterlockRequest) {
    return apiClient.post<import('@/types').ToolInterlock>('/admin/tool-interlocks', body)
  },
  removeInterlock(id: string) {
    return apiClient.delete<{ deleted: boolean }>(`/admin/tool-interlocks/${id}`)
  },
})

/** #182: resource-level attributes, whatever the kind. */
/** #225: the sign-in and logout pages for apps signing members in through CS:S. */
export const oauthApi = withErrorGuard({
  request(id: string) {
    return apiClient.get<import('@/types').OAuthRequestView>(`/oauth/requests/${id}`)
  },
  decide(id: string, approve: boolean) {
    return apiClient.post<import('@/types').OAuthRedirect>(`/oauth/requests/${id}/decision`, {
      approve,
    })
  },
  endSession(params: {
    id_token_hint?: string
    post_logout_redirect_uri?: string
    state?: string
  }) {
    return apiClient.post<import('@/types').OAuthRedirect>('/oauth/end-session', params)
  },
})

/** #226: how messages from apps reach the signed-in member. */
export const notifyApi = withErrorGuard({
  preferences() {
    return apiClient.get<import('@/types').NotifyAppChoices[]>('/notify/preferences')
  },
  setPreferences(client: string, body: { enabled?: boolean; kinds?: Record<string, boolean> }) {
    return apiClient.put<{ saved: boolean }>(`/notify/preferences/${client}`, body)
  },
})

/** #225: the apps that may sign members in through CS:S. */
export const oauthAdminApi = withErrorGuard({
  list() {
    return apiClient.get<import('@/types').OAuthClient[]>('/admin/oauth/clients')
  },
  create(body: import('@/types').OAuthClientRequest) {
    return apiClient.post<import('@/types').OAuthClientWithSecret>('/admin/oauth/clients', body)
  },
  update(id: string, body: import('@/types').OAuthClientRequest) {
    return apiClient.patch<import('@/types').OAuthClient>(`/admin/oauth/clients/${id}`, body)
  },
  remove(id: string) {
    return apiClient.delete<{ deleted: boolean }>(`/admin/oauth/clients/${id}`)
  },
  rotateSecret(id: string) {
    return apiClient.post<import('@/types').OAuthClientWithSecret>(
      `/admin/oauth/clients/${id}/secret`
    )
  },
  rotateKeys() {
    return apiClient.post<{ kid: string }>('/admin/oauth/keys/rotate')
  },
})

/** #256: the documents visitors read and agree to at the visitor kiosk. */
export const visitorDocumentsApi = withErrorGuard({
  list() {
    return apiClient.get<import('@/types').VisitorDocument[]>('/admin/visitors/documents')
  },
  create(body: import('@/types').VisitorDocumentCreate) {
    return apiClient.post<import('@/types').VisitorDocument>('/admin/visitors/documents', body)
  },
  update(id: string, body: import('@/types').VisitorDocumentUpdate) {
    return apiClient.patch<import('@/types').VisitorDocument>(
      `/admin/visitors/documents/${id}`,
      body
    )
  },
  versions(id: string) {
    return apiClient.get<import('@/types').VisitorDocumentVersion[]>(
      `/admin/visitors/documents/${id}/versions`
    )
  },
  publish(id: string, body: { title: string; kind: string; body: string }) {
    return apiClient.post<import('@/types').VisitorDocumentVersion>(
      `/admin/visitors/documents/${id}/versions`,
      body
    )
  },
  preview(body: string) {
    return apiClient.post<{ html: string }>('/admin/visitors/documents/preview', { body })
  },
})

/** #296: signing the membership documents on the page. */
export const memberDocumentsApi = withErrorGuard({
  step(stepId: string) {
    return apiClient.get<import('@/types').SigningStepView>(`/member-documents/steps/${stepId}`)
  },
  sign(stepId: string, body: import('@/types').SignRequest) {
    return apiClient.post<import('@/types').SigningStepView>(
      `/member-documents/steps/${stepId}/sign`,
      body
    )
  },
  setDocuments(stepId: string, documentIds: string[]) {
    return apiClient.put<import('@/types').SigningStepView>(
      `/member-documents/steps/${stepId}/documents`,
      { document_ids: documentIds }
    )
  },
  mine() {
    return apiClient.get<import('@/types').SignatureSummary[]>('/member-documents/signatures/me')
  },
  ofMember(userId: string) {
    return apiClient.get<import('@/types').SignatureSummary[]>(
      `/member-documents/users/${userId}/signatures`
    )
  },
  signedCopy(id: string) {
    return apiClient.get<import('@/types').SignedCopy>(`/member-documents/signatures/${id}`)
  },
})

/** A drawn signature as an object URL, fetched with the caller's token. */
export async function signatureDrawingUrl(id: string): Promise<string | null> {
  try {
    const res = await apiClient.raw.get(`/member-documents/signatures/${id}/drawing`, {
      responseType: 'blob',
    })
    return URL.createObjectURL(res.data as Blob)
  } catch {
    return null
  }
}

/** #256 part 4b: the signed-in member's own visitor pass. */
export const visitorPassApi = withErrorGuard({
  mine() {
    return apiClient.get<{ active: boolean; issued_at: string | null }>('/visitors/passes/mine')
  },
  issue() {
    return apiClient.post<{ pass: string; issued_at: string }>('/visitors/passes/mine')
  },
  revoke() {
    return apiClient.delete<{ revoked: number }>('/visitors/passes/mine')
  },
})

/** #256 part 6: the visits made at the kiosks. */
export const visitsApi = withErrorGuard({
  list(before?: string) {
    return apiClient.get<import('@/types').VisitSummary[]>('/admin/visitors/visits', {
      limit: 50,
      ...(before ? { before } : {}),
    })
  },
  get(id: string) {
    return apiClient.get<import('@/types').VisitRecord>(`/admin/visitors/visits/${id}`)
  },
  hold(id: string, reason: string) {
    return apiClient.post<{ id: string; held_at: string; hold_reason: string }>(
      `/admin/visitors/visits/${id}/hold`,
      { reason }
    )
  },
  release(id: string) {
    return apiClient.delete<{ id: string; held_at: null }>(`/admin/visitors/visits/${id}/hold`)
  },
  removed() {
    return apiClient.get<import('@/types').VisitTombstone[]>('/admin/visitors/removed')
  },
  sweep() {
    return apiClient.post<{ visits: number; signatures: number; photos: number }>(
      '/admin/visitors/sweep'
    )
  },
})

/** #256 part 2: the visitor kiosks, and pairing their displays. */
export const visitorKiosksApi = withErrorGuard({
  list() {
    return apiClient.get<import('@/types').VisitorKiosk[]>('/admin/visitors/kiosks')
  },
  create(name: string) {
    return apiClient.post<import('@/types').VisitorKiosk>('/admin/visitors/kiosks', { name })
  },
  update(id: string, body: { name?: string; take_photo?: boolean; host_tap?: string }) {
    return apiClient.patch<import('@/types').VisitorKiosk>(`/admin/visitors/kiosks/${id}`, body)
  },
  devices() {
    return apiClient.get<import('@/types').SpaceDeviceSummary[]>('/admin/devices')
  },
  bindings() {
    return apiClient.get<import('@/types').DeviceBinding[]>('/admin/device-bindings')
  },
  invite() {
    return apiClient.post<{ device_code: string; expires_at: string }>('/admin/devices/invite', {})
  },
  /** The display is bound in the `kiosk` role; it holds no lease, so a lost link is ignored. */
  bindDisplay(kiosk: string, device: string, name: string) {
    return apiClient.post<import('@/types').DeviceBinding>('/admin/device-bindings', {
      resource_id: kiosk,
      device_id: device,
      role: 'kiosk',
      name,
      on_disconnect: 'ignore',
    })
  },
  unbind(binding: string) {
    return apiClient.delete<{ deleted: boolean }>(`/admin/device-bindings/${binding}`)
  },
})

export const resourcesApi = withErrorGuard({
  /** #228: every resource's administrator-set attributes. */
  list() {
    return apiClient.get<import('@/types').ResourceSummary[]>('/admin/resources')
  },
  update(id: string, body: import('@/types').UpdateResourceRequest) {
    return apiClient.patch<import('@/types').ResourceSummary>(`/admin/resources/${id}`, body)
  },
  /** #190: every resource in use, with who opened it. */
  sessions() {
    return apiClient.get<import('@/types').OpenSessionView[]>('/admin/resources/sessions')
  },
  /** #190: end a resource's open session from the platform. */
  stop(id: string) {
    return apiClient.post<import('@/types').SessionEnded>(`/admin/resources/${id}/stop`)
  },
  /** #271: the access rules on any resource -- a door's or a tool's. */
  listRules(id: string) {
    return apiClient.get<import('@/types').DoorAccessRule[]>(`/admin/resources/${id}/rules`)
  },
  addRule(id: string, body: import('@/types').AddDoorRuleRequest) {
    return apiClient.post<import('@/types').DoorAccessRule>(`/admin/resources/${id}/rules`, body)
  },
  removeRule(id: string, ruleId: string) {
    return apiClient.delete<void>(`/admin/resources/${id}/rules/${ruleId}`)
  },
})

export const powerApi = withErrorGuard({
  config() {
    return apiClient.get<import('@/types').PowerConfig>('/admin/power/config')
  },
  listCircuits() {
    return apiClient.get<import('@/types').PowerCircuit[]>('/admin/power/circuits')
  },
  getCircuit(id: string) {
    return apiClient.get<import('@/types').PowerCircuitDetail>(`/admin/power/circuits/${id}`)
  },
  createCircuit(body: import('@/types').CreateCircuitRequest) {
    return apiClient.post<import('@/types').PowerCircuit>('/admin/power/circuits', body)
  },
  updateCircuit(id: string, body: import('@/types').UpdateCircuitRequest) {
    return apiClient.patch<import('@/types').PowerCircuit>(`/admin/power/circuits/${id}`, body)
  },
  removeCircuit(id: string) {
    return apiClient.delete<void>(`/admin/power/circuits/${id}`)
  },
  listOutlets(circuitId?: string) {
    return apiClient.get<import('@/types').PowerOutlet[]>(
      '/admin/power/outlets',
      circuitId ? { circuit_id: circuitId } : undefined
    )
  },
  getOutlet(id: string) {
    return apiClient.get<import('@/types').PowerOutletDetail>(`/admin/power/outlets/${id}`)
  },
  createOutlet(body: import('@/types').CreateOutletRequest) {
    return apiClient.post<import('@/types').PowerOutlet>('/admin/power/outlets', body)
  },
  updateOutlet(id: string, body: import('@/types').UpdateOutletRequest) {
    return apiClient.patch<import('@/types').PowerOutlet>(`/admin/power/outlets/${id}`, body)
  },
  removeOutlet(id: string) {
    return apiClient.delete<void>(`/admin/power/outlets/${id}`)
  },
  listReceptacles(outletId?: string) {
    return apiClient.get<import('@/types').PowerReceptacle[]>(
      '/admin/power/receptacles',
      outletId ? { outlet_id: outletId } : undefined
    )
  },
  createReceptacle(body: import('@/types').CreateReceptacleRequest) {
    return apiClient.post<import('@/types').PowerReceptacle>('/admin/power/receptacles', body)
  },
  updateReceptacle(id: string, body: import('@/types').UpdateReceptacleRequest) {
    return apiClient.patch<import('@/types').PowerReceptacle>(
      `/admin/power/receptacles/${id}`,
      body
    )
  },
  removeReceptacle(id: string) {
    return apiClient.delete<void>(`/admin/power/receptacles/${id}`)
  },
  assignToolReceptacle(toolId: string, receptacleId: string | null) {
    return apiClient.put<void>(`/admin/power/tools/${toolId}/receptacle`, {
      receptacle_id: receptacleId,
    })
  },
  telemetry() {
    return apiClient.get<import('@/types').PowerTelemetry>('/admin/power/telemetry')
  },
  reenableCircuit(id: string) {
    return apiClient.post<void>(`/admin/power/circuits/${id}/reenable`)
  },
  reenableTool(toolId: string) {
    return apiClient.post<void>(`/admin/power/tools/${toolId}/reenable`)
  },
})

// Per-member rate tiers API (#34).
export const tiersApi = withErrorGuard({
  listTiers(toolId: string) {
    return apiClient.get<import('@/types').ToolRateTier[]>(
      `/admin/tool-tiers/tools/${toolId}/tiers`
    )
  },
  createTier(toolId: string, body: import('@/types').CreateTierRequest) {
    return apiClient.post<import('@/types').ToolRateTier>(
      `/admin/tool-tiers/tools/${toolId}/tiers`,
      body
    )
  },
  updateTier(tierId: string, body: import('@/types').UpdateTierRequest) {
    return apiClient.patch<import('@/types').ToolRateTier>(
      `/admin/tool-tiers/tiers/${tierId}`,
      body
    )
  },
  removeTier(tierId: string) {
    return apiClient.delete<void>(`/admin/tool-tiers/tiers/${tierId}`)
  },
  listAssignments(toolId: string) {
    return apiClient.get<import('@/types').ToolTierAssignment[]>(
      `/admin/tool-tiers/tools/${toolId}/assignments`
    )
  },
  assignTier(userId: string, toolId: string, tierId: string) {
    return apiClient.put<void>(`/admin/tool-tiers/users/${userId}/tools/${toolId}`, {
      tier_id: tierId,
    })
  },
  clearTier(userId: string, toolId: string) {
    return apiClient.delete<void>(`/admin/tool-tiers/users/${userId}/tools/${toolId}`)
  },
})

// Membership plans, their Stripe prices, and per-member dues (#274).
export interface MembershipPlanPrice {
  price_id: string
  is_checkout: boolean
  from_config: boolean
}
export interface MembershipPlan {
  id: string
  name: string
  description: string
  due_amount: string
  due_period: 'monthly' | 'quarterly' | 'yearly'
  member_role: string
  lapsed_role: string
  offered: boolean
  is_default: boolean
  archived: boolean
  enrolled: number
  assigned: number
  lapsed: number
  exempt: number
  overridden: number
  prices: MembershipPlanPrice[]
  checkout_price: string | null
  /** Roles an enrolled member holds besides the tier (#271), by name. */
  extra_roles: string[]
}
export interface MembershipPlanFields {
  name: string
  description: string
  due_amount: string
  due_period: string
  member_role: string
  lapsed_role: string
  offered: boolean
}
export interface DuesOverride {
  id: string
  kind: 'amount' | 'exempt'
  amount: string | null
  reason: string
  set_by: string | null
  ends_at: string | null
  revoked_at: string | null
  revoked_by: string | null
  created_at: string
}
export type ProposalStatus = 'open' | 'applied' | 'dismissed' | 'superseded'
/** A role change the membership module held for an administrator. */
export interface RoleProposal {
  id: string
  user_id: string
  user_name: string
  user_email: string
  change: 'tier' | 'plan_role'
  kind: 'grant' | 'removal'
  from_role: string | null
  to_role: string | null
  reason: string
  status: ProposalStatus
  first_seen_at: string
  last_seen_at: string
  resolved_at: string | null
}
export type AutomationMode = 'automatic' | 'shadow' | 'off'
/** A scope's rule for one kind of change; `inherit` is no rule of its own. */
export type ScopeMode = AutomationMode | 'inherit'
/** Everyone, members who signed up through checkout, or those imported. */
export type AutomationScope = 'everyone' | 'checkout' | 'import'
export interface ScopeModes {
  grant: ScopeMode
  removal: ScopeMode
}
export interface PersonModes extends ScopeModes {
  user_id: string
  full_name: string
  email: string
}
/** What the membership module may do on its own, by how a member arrived. */
export interface MembershipAutomation {
  everyone: ScopeModes
  checkout: ScopeModes
  import: ScopeModes
  people: PersonModes[]
}
/** One person's rules, how they arrived, and what applies to them. */
export interface PersonAutomation extends ScopeModes {
  arrival: 'checkout' | 'import' | null
  effective: { grant: AutomationMode; removal: AutomationMode }
}
export interface MemberDues {
  plan_id: string
  plan_name: string
  enrolled: boolean
  next_due_at: string | null
  balance: string
  in_force: DuesOverride | null
  plan_due_amount: string
  due_amount: string
  exempt: boolean
  history: DuesOverride[]
}
/** One member the onboarding gate holds (#298). */
export interface OnboardingWaiting {
  user_id: string
  full_name: string
  email: string
  held_since: string
  last_reminded_at: string | null
  emails_sent: number
  days_waiting: number
  /** The launch's grace deadline, for an existing member given one (#299). */
  deadline: string | null
}
/** What the onboarding launch did, or would do (#299). Counts only. */
export interface OnboardingLaunch {
  dry_run: boolean
  members: number
  already_finished: number
  already_in_grace: number
  to_be_given_grace: number
  given_grace: number
  deadline: string
  gate_on: boolean
  emails_on: boolean
}
export interface OnboardingStatus {
  required: boolean
  emails: boolean
  reminder_days: number
  reminder_max: number
  waiting: OnboardingWaiting[]
}
/** One onboarding email as it would be sent (#298). */
export type OnboardingMailPreview = (
  { kind: 'first' } | { kind: 'reminder'; number: number; of: number }
) & { subject: string; body: string }
export interface SetDuesOverride {
  kind: 'amount' | 'exempt'
  amount?: string
  reason: string
  ends_at?: string
}

export const membershipAdminApi = withErrorGuard({
  listPlans() {
    return apiClient.get<MembershipPlan[]>('/admin/membership/plans')
  },
  createPlan(body: MembershipPlanFields) {
    return apiClient.post<MembershipPlan>('/admin/membership/plans', body)
  },
  updatePlan(planId: string, body: Partial<MembershipPlanFields>) {
    return apiClient.put<MembershipPlan>(`/admin/membership/plans/${planId}`, body)
  },
  archivePlan(planId: string, archived: boolean) {
    return apiClient.post<MembershipPlan>(`/admin/membership/plans/${planId}/archive`, {
      archived,
    })
  },
  deletePlan(planId: string) {
    return apiClient.delete<void>(`/admin/membership/plans/${planId}`)
  },
  setPlanPrices(planId: string, prices: string[], checkoutPrice: string | null) {
    return apiClient.put<MembershipPlan>(`/admin/membership/plans/${planId}/prices`, {
      prices,
      checkout_price: checkoutPrice,
    })
  },
  setPlanRoles(planId: string, roles: string[]) {
    return apiClient.put<MembershipPlan>(`/admin/membership/plans/${planId}/roles`, { roles })
  },
  memberDues(userId: string) {
    return apiClient.get<MemberDues>(`/admin/membership/users/${userId}/dues-override`)
  },
  setMemberPlan(userId: string, planId: string | null) {
    return apiClient.put<MembershipPlan>(`/admin/membership/users/${userId}/plan`, {
      plan_id: planId,
    })
  },
  setMemberOverride(userId: string, body: SetDuesOverride) {
    return apiClient.put<MemberDues>(`/admin/membership/users/${userId}/dues-override`, body)
  },
  clearMemberOverride(userId: string) {
    return apiClient.delete<MemberDues>(`/admin/membership/users/${userId}/dues-override`)
  },
  listProposals(status: ProposalStatus = 'open') {
    return apiClient.get<RoleProposal[]>(`/admin/membership/proposals?status=${status}`)
  },
  applyProposal(id: string) {
    return apiClient.post<null>(`/admin/membership/proposals/${id}/apply`, {})
  },
  dismissProposal(id: string) {
    return apiClient.post<null>(`/admin/membership/proposals/${id}/dismiss`, {})
  },
  automation() {
    return apiClient.get<MembershipAutomation>('/admin/membership/automation')
  },
  setAutomation(body: { scope: AutomationScope } & ScopeModes) {
    return apiClient.put<MembershipAutomation>('/admin/membership/automation', body)
  },
  personAutomation(userId: string) {
    return apiClient.get<PersonAutomation>(`/admin/membership/users/${userId}/automation`)
  },
  setPersonAutomation(userId: string, body: ScopeModes) {
    return apiClient.put<PersonAutomation>(`/admin/membership/users/${userId}/automation`, body)
  },
  /** Who the onboarding gate holds, longest-waiting first (#298). */
  onboarding() {
    return apiClient.get<OnboardingStatus>('/admin/membership/onboarding')
  },
  /** The onboarding emails exactly as they would be sent (#298). */
  onboardingPreview() {
    return apiClient.get<OnboardingMailPreview[]>('/admin/membership/onboarding/preview')
  },
  /** Give existing members their grace period, or count who it would (#299). */
  launchOnboarding(dryRun: boolean) {
    return apiClient.post<OnboardingLaunch>('/admin/membership/onboarding/launch', {
      dry_run: dryRun,
    })
  },
})

// Wraps every method on an API object so a rejected request (network
// failure, or any non-2xx response, since apiClient/axios reject on
// those) resolves to the same ApiResponse<T> failure shape a handled
// API-level error already does, instead of throwing. Callers can then
// always just check `.success`/`.error` — no per-call-site try/catch
// needed, and no risk of a forgotten one leaving a loading/saving flag
// stuck or a failure passing with no user-facing feedback.
function withErrorGuard<T extends Record<string, (...args: any[]) => Promise<ApiResponse<any>>>>(
  api: T
): T {
  const guarded = {} as T
  // `Object.entries`, not `api[key]`: under `noUncheckedIndexedAccess` an
  // index read is `T[k] | undefined` and the call below is unprovable.
  for (const [key, fn] of Object.entries(api) as [keyof T, T[keyof T]][]) {
    guarded[key] = (async (...args: any[]) => {
      try {
        return await fn(...args)
      } catch (e: unknown) {
        // `envelopeError` with no fallback, deliberately.
        //
        // This guard's job is that the method never rejects. It is not in a
        // position to say what went wrong: it wraps every method on the
        // object, so the only message it could offer is a generic one, and a
        // generic message here *shadows* the specific one the call site
        // already has. Every failure path in DoorCheckinView and
        // DoorManagement ends in `r.error || '<what this call was doing>'`,
        // and none of them could fire while this filled `error` in first.
        //
        // The browser tier caught it twice: first as "Network Error" reaching
        // the user, then -- after that was fixed -- as "Door request failed"
        // where the door page's own "Failed to load door" belonged.
        return envelopeError(e)
      }
    }) as T[keyof T]
  }
  return guarded
}

// Doors API
export const doorsApi = withErrorGuard({
  // Member-facing
  info(doorId: string) {
    return apiClient.get<import('@/types').DoorInfo>(`/doors/${doorId}/info`)
  },
  checkin(doorId: string) {
    return apiClient.post<import('@/types').DoorCheckinResult>(`/doors/${doorId}/checkin`)
  },

  // Admin
  list() {
    return apiClient.get<import('@/types').Door[]>('/admin/doors')
  },
  get(doorId: string) {
    return apiClient.get<import('@/types').DoorDetail>(`/admin/doors/${doorId}`)
  },
  create(body: import('@/types').CreateDoorRequest) {
    return apiClient.post<import('@/types').Door>('/admin/doors', body)
  },
  update(doorId: string, body: import('@/types').UpdateDoorRequest) {
    return apiClient.patch<import('@/types').Door>(`/admin/doors/${doorId}`, body)
  },
  remove(doorId: string) {
    return apiClient.delete<void>(`/admin/doors/${doorId}`)
  },
  unlock(doorId: string) {
    return apiClient.post<{ unlocked: boolean }>(`/admin/doors/${doorId}/unlock`)
  },
  republish(doorId: string) {
    return apiClient.post<{ republished: boolean }>(`/admin/doors/${doorId}/republish`)
  },
  qrUrl(doorId: string) {
    return apiClient.get<{ url: string }>(`/admin/doors/${doorId}/qr`)
  },
  events(doorId: string, params?: { limit?: number; offset?: number }) {
    return apiClient.get<import('@/types').DoorAccessEvent[]>(
      `/admin/doors/${doorId}/events`,
      params
    )
  },
  listRules(doorId: string) {
    return apiClient.get<import('@/types').DoorAccessRule[]>(`/admin/doors/${doorId}/rules`)
  },
  addRule(doorId: string, body: import('@/types').AddDoorRuleRequest) {
    return apiClient.post<import('@/types').DoorAccessRule>(`/admin/doors/${doorId}/rules`, body)
  },
  removeRule(doorId: string, ruleId: string) {
    return apiClient.delete<void>(`/admin/doors/${doorId}/rules/${ruleId}`)
  },
})

// MFA API functions
export const mfaApi = {
  status() {
    return apiClient.get<import('@/types').MfaStatus>('/auth/mfa/status')
  },
  totpSetup(label?: string) {
    return apiClient.post<import('@/types').MfaTotpSetup>('/auth/mfa/totp/setup', { label })
  },
  totpConfirm(code: string, id?: string) {
    return apiClient.post<import('@/types').MfaRecoveryCodes>('/auth/mfa/totp/confirm', {
      code,
      id,
    })
  },
  totpDisable(id: string) {
    return apiClient.delete<void>(`/auth/mfa/totp/${id}`)
  },
  listWebauthn() {
    return apiClient.get<import('@/types').MfaWebauthnCredential[]>('/auth/mfa/webauthn')
  },
  webauthnRegisterBegin(label: string) {
    return apiClient.post<import('@/types').MfaWebauthnRegisterBegin>(
      '/auth/mfa/webauthn/register/begin',
      { label }
    )
  },
  webauthnRegisterFinish(challenge_token: string, response: unknown) {
    return apiClient.post<{ credential_id: string }>('/auth/mfa/webauthn/register/finish', {
      challenge_token,
      response,
    })
  },
  webauthnRemove(id: string) {
    return apiClient.delete<void>(`/auth/mfa/webauthn/${id}`)
  },
  regenerateRecoveryCodes() {
    return apiClient.post<import('@/types').MfaRecoveryCodes>('/auth/mfa/recovery-codes/regenerate')
  },
  verify(body: {
    challenge_token: string
    method: 'totp' | 'webauthn' | 'recovery'
    code?: string
    response?: unknown
  }) {
    return apiClient.post<import('@/types').LoginResponse>('/auth/mfa/verify', body)
  },
}

/**
 * Account recovery and email confirmation.
 *
 * Every call here is unauthenticated -- the token in the body is the
 * credential, and none of these ever carries a session. `mfaApi.verify` is the
 * existing precedent for that shape.
 *
 * Note what is deliberately absent: a `validate(token)` call. Answering "is
 * this token good?" without spending it would be a free oracle on a public
 * endpoint, and the only thing it buys is a slightly better message.
 */
export const accountApi = {
  requestPasswordReset(email: string) {
    return apiClient.post<void>('/auth/password-reset/request', { email })
  },
  consumePasswordReset(token: string, new_password: string) {
    return apiClient.post<void>('/auth/password-reset/consume', { token, new_password })
  },
  verifyEmail(token: string) {
    return apiClient.post<void>('/auth/email/verify', { token })
  },
  resendVerification(email: string) {
    return apiClient.post<void>('/auth/email/resend', { email })
  },
}

// Webhooks API functions (admin only)
export const webhooksApi = {
  // --- Auth headers (reusable write-only credentials) ---
  listAuthHeaders() {
    return apiClient.get<import('@/types').WebhookAuthHeader[]>('/admin/webhooks/auth-headers')
  },
  createAuthHeader(data: import('@/types').CreateAuthHeaderRequest) {
    return apiClient.post<import('@/types').WebhookAuthHeader>('/admin/webhooks/auth-headers', data)
  },
  updateAuthHeader(id: string, data: import('@/types').UpdateAuthHeaderRequest) {
    return apiClient.patch<import('@/types').WebhookAuthHeader>(
      `/admin/webhooks/auth-headers/${id}`,
      data
    )
  },
  deleteAuthHeader(id: string) {
    return apiClient.delete<void>(`/admin/webhooks/auth-headers/${id}`)
  },

  // --- Event type catalog ---
  listEventTypes() {
    return apiClient.get<import('@/types').WebhookEventType[]>('/admin/webhooks/event-types')
  },

  // --- Webhooks ---
  listWebhooks() {
    return apiClient.get<import('@/types').Webhook[]>('/admin/webhooks')
  },
  getWebhook(id: string) {
    return apiClient.get<import('@/types').Webhook>(`/admin/webhooks/${id}`)
  },
  createWebhook(data: import('@/types').CreateWebhookRequest) {
    return apiClient.post<import('@/types').Webhook>('/admin/webhooks', data)
  },
  updateWebhook(id: string, data: import('@/types').UpdateWebhookRequest) {
    return apiClient.patch<import('@/types').Webhook>(`/admin/webhooks/${id}`, data)
  },
  deleteWebhook(id: string) {
    return apiClient.delete<void>(`/admin/webhooks/${id}`)
  },
  testWebhook(id: string) {
    return apiClient.post<{ delivered: boolean; error?: string }>(`/admin/webhooks/${id}/test`)
  },

  // --- Deliveries ---
  listDeliveries(params?: { webhook_id?: string; limit?: number; offset?: number }) {
    return apiClient.get<import('@/types').WebhookDelivery[]>('/admin/webhooks/deliveries', params)
  },
}

// Tools API functions
export const toolsApi = {
  // List tools (staff only)
  getTools(query?: ToolQuery): Promise<ApiResponse<Tool[]>> {
    return apiClient.get<Tool[]>('/tools', query).catch((error) => {
      console.error('Error fetching tools:', error)
      return { ...envelopeError(error, 'Failed to fetch tools'), data: [] }
    })
  },

  // Get a specific tool (staff only)
  getTool(toolId: string): Promise<ApiResponse<Tool>> {
    return apiClient.get<Tool>(`/tools/${toolId}`).catch((error) => {
      console.error('Error fetching tool:', error)
      return envelopeError(error, 'Failed to fetch tool')
    })
  },

  // Create a new tool (staff only)
  createTool(toolData: CreateToolRequest): Promise<ApiResponse<Tool>> {
    return apiClient.post<Tool>('/tools', toolData).catch((error) => {
      console.error('Error creating tool:', error)
      return envelopeError(error, 'Failed to create tool')
    })
  },

  // Update a tool (staff only)
  updateTool(toolId: string, updates: UpdateToolRequest): Promise<ApiResponse<Tool>> {
    return apiClient.put<Tool>(`/tools/${toolId}`, updates).catch((error) => {
      console.error('Error updating tool:', error)
      return envelopeError(error, 'Failed to update tool')
    })
  },

  // Delete a tool (staff only)
  deleteTool(toolId: string): Promise<ApiResponse<void>> {
    return apiClient.delete<void>(`/tools/${toolId}`).catch((error) => {
      console.error('Error deleting tool:', error)
      return envelopeError(error, 'Failed to delete tool')
    })
  },

  // Change tool status (staff only)
  changeToolStatus(
    toolId: string,
    statusData: ChangeToolStatusRequest
  ): Promise<ApiResponse<Tool>> {
    return apiClient.put<Tool>(`/tools/${toolId}/status`, statusData).catch((error) => {
      console.error('Error changing tool status:', error)
      return envelopeError(error, 'Failed to change tool status')
    })
  },

  // Get tool events (staff only)
  getToolEvents(toolId: string): Promise<ApiResponse<ToolEvent[]>> {
    return apiClient.get<ToolEvent[]>(`/tools/${toolId}/events`).catch((error) => {
      console.error('Error fetching tool events:', error)
      return { ...envelopeError(error, 'Failed to fetch tool events'), data: [] }
    })
  },

  // Get available tools (members)
  getAvailableTools(): Promise<ApiResponse<Tool[]>> {
    return apiClient.get<Tool[]>('/tools/available').catch((error) => {
      console.error('Error fetching available tools:', error)
      return { ...envelopeError(error, 'Failed to fetch available tools'), data: [] }
    })
  },

  // Check if user can use a tool (members)
  canUseTool(toolId: string): Promise<ApiResponse<{ can_use: boolean; reason?: string }>> {
    return apiClient
      .get<{ can_use: boolean; reason?: string }>(`/tools/${toolId}/can-use`)
      .catch((error) => {
        console.error('Error checking tool usage:', error)
        return {
          ...envelopeError(error, 'Failed to check tool usage'),
          data: { can_use: false },
        }
      })
  },

  // Update tool status helper (shortcut method)
  //
  // `status` is a ToolStatus, not a string. It was typed as `string` and passed
  // straight into changeToolStatus, whose request type requires the enum -- so
  // any caller could send an arbitrary status the server would reject, and
  // nothing said so until the type-strictness ratchet included this file.
  updateToolStatus(toolId: string, status: ToolStatus, notes?: string): Promise<ApiResponse<Tool>> {
    return this.changeToolStatus(toolId, { status, notes })
  },

  // Get tool training steps (if available)
  getToolTrainingSteps(toolId: string): Promise<ApiResponse<any[]>> {
    return apiClient.get<any[]>(`/training/tools/${toolId}/steps`).catch((error) => {
      // The error is logged rather than discarded. This previously swallowed
      // it entirely and reported success with an empty list, so a 500 or a
      // dropped connection was indistinguishable from "this tool has no
      // training steps" -- on a system that gates machine access on training,
      // that is a failure that reads as an answer.
      //
      // What this does NOT do is distinguish the two: the empty-list fallback
      // is kept because callers render it directly and changing that is a UI
      // decision. A caller that needs to tell them apart cannot, yet.
      console.warn(`Could not load training steps for tool ${toolId}:`, error)
      return { success: true, data: [] }
    })
  },
}

// Training API functions
export const trainingApi = {
  // === Training Steps ===

  // The space's own course (onboarding): the caller's progress, or a member's
  // for someone who may certify training.
  getSpaceCourseOverview(userId?: string): Promise<ApiResponse<SpaceCourseOverview>> {
    const path = userId ? `/training/space/overview/${userId}` : '/training/space/overview/me'
    return apiClient.get<SpaceCourseOverview>(path).catch((error) => {
      console.error('Error fetching the space course:', error)
      return envelopeError(error, "Failed to load the space's course")
    })
  },

  // Get training steps
  getTrainingSteps(query?: TrainingQuery): Promise<ApiResponse<TrainingStep[]>> {
    return apiClient.get<TrainingStep[]>('/training/steps', query).catch((error) => {
      console.error('Error fetching training steps:', error)
      return { ...envelopeError(error, 'Failed to fetch training steps'), data: [] }
    })
  },

  // Get training step by ID
  getTrainingStep(stepId: string): Promise<ApiResponse<TrainingStep>> {
    return apiClient.get<TrainingStep>(`/training/steps/${stepId}`).catch((error) => {
      console.error('Error fetching training step:', error)
      return envelopeError(error, 'Failed to fetch training step')
    })
  },

  // Create training step (staff only)
  createTrainingStep(stepData: CreateTrainingStepRequest): Promise<ApiResponse<TrainingStep>> {
    return apiClient.post<TrainingStep>('/training/steps', stepData).catch((error) => {
      console.error('Error creating training step:', error)
      return envelopeError(error, 'Failed to create training step')
    })
  },

  // Update training step (staff only)
  updateTrainingStep(
    stepId: string,
    updates: UpdateTrainingStepRequest
  ): Promise<ApiResponse<TrainingStep>> {
    return apiClient.put<TrainingStep>(`/training/steps/${stepId}`, updates).catch((error) => {
      console.error('Error updating training step:', error)
      return envelopeError(error, 'Failed to update training step')
    })
  },

  // Delete training step (staff only)
  deleteTrainingStep(stepId: string): Promise<ApiResponse<void>> {
    return apiClient.delete<void>(`/training/steps/${stepId}`).catch((error) => {
      console.error('Error deleting training step:', error)
      return envelopeError(error, 'Failed to delete training step')
    })
  },

  // Update training step position/order (staff only)
  updateTrainingStepPosition(stepId: string, newPosition: number): Promise<ApiResponse<void>> {
    return apiClient
      .put<void>(`/training/steps/${stepId}/position`, { step_number: newPosition })
      .catch((error) => {
        console.error('Error updating training step position:', error)
        return envelopeError(error, 'Failed to update training step position')
      })
  },

  // === Prerequisites ===

  // Get training prerequisites
  getTrainingPrerequisites(stepId: string): Promise<ApiResponse<TrainingStep[]>> {
    return apiClient
      .get<TrainingStep[]>(`/training/steps/${stepId}/prerequisites`)
      .catch((error) => {
        console.error('Error fetching training prerequisites:', error)
        return {
          ...envelopeError(error, 'Failed to fetch training prerequisites'),
          data: [],
        }
      })
  },

  // Add training prerequisite (staff only)
  addTrainingPrerequisite(
    data: CreateTrainingPrerequisiteRequest
  ): Promise<ApiResponse<TrainingPrerequisite>> {
    // The route and the body both come from the server, not from a guess.
    // `api/training.rs:130` declares
    // `POST /training/steps/{step_id}/prerequisites` taking a bare `Json<Uuid>`
    // -- this used to post an object to `/training/prerequisites`, which is not
    // a route at all, so adding a prerequisite could not work from anywhere in
    // the UI.
    return apiClient
      .post<TrainingPrerequisite>(
        `/training/steps/${data.training_step_id}/prerequisites`,
        data.prerequisite_step_id
      )
      .catch((error) => {
        console.error('Error adding training prerequisite:', error)
        return envelopeError(error, 'Failed to add training prerequisite')
      })
  },

  // Remove training prerequisite (staff only)
  removeTrainingPrerequisite(prerequisiteId: string): Promise<ApiResponse<void>> {
    return apiClient.delete<void>(`/training/prerequisites/${prerequisiteId}`).catch((error) => {
      console.error('Error removing training prerequisite:', error)
      return envelopeError(error, 'Failed to remove training prerequisite')
    })
  },

  // === User Progress ===

  // Get user training progress
  getUserTrainingProgress(
    userId: string,
    query?: TrainingQuery
  ): Promise<ApiResponse<UserTrainingProgress[]>> {
    return apiClient
      .get<UserTrainingProgress[]>(`/training/progress/${userId}`, query)
      .catch((error) => {
        console.error('Error fetching user training progress:', error)
        return {
          ...envelopeError(error, 'Failed to fetch user training progress'),
          data: [],
        }
      })
  },

  // Start training session
  startTrainingSession(
    userId: string,
    data: StartTrainingRequest
  ): Promise<ApiResponse<UserTrainingProgress>> {
    return apiClient
      .post<UserTrainingProgress>(`/training/progress/${userId}/start`, data)
      .catch((error) => {
        console.error('Error starting training session:', error)
        return envelopeError(error, 'Failed to start training session')
      })
  },

  // Complete training session (instructor only)
  completeTrainingSession(
    userId: string,
    data: CompleteTrainingRequest
  ): Promise<ApiResponse<UserTrainingProgress>> {
    return apiClient
      .post<UserTrainingProgress>(`/training/progress/${userId}/complete`, data)
      .catch((error) => {
        console.error('Error completing training session:', error)
        return envelopeError(error, 'Failed to complete training session')
      })
  },

  // === Tool Training Overview ===

  // Get tool training overview for user
  getToolTrainingOverview(
    toolId: string,
    userId?: string
  ): Promise<ApiResponse<ToolTrainingOverview>> {
    const url = userId
      ? `/training/tools/${toolId}/overview/${userId}`
      : `/training/tools/${toolId}/overview/me`
    return apiClient.get<ToolTrainingOverview>(url).catch((error) => {
      console.error('Error fetching tool training overview:', error)
      return envelopeError(error, 'Failed to fetch tool training overview')
    })
  },

  // Check if user can access tool
  canAccessTool(toolId: string, userId?: string): Promise<ApiResponse<boolean>> {
    // dev's route, which is the one the server declares
    // (api/training.rs:178); ours addressed `/tools/{id}/can-access/{user}`,
    // which is not a route. Our error extraction, because `error.message` is
    // the axios status restated and discards the server's own words.
    const url = userId ? `/training/access/${toolId}/${userId}` : `/training/access/${toolId}`
    return apiClient.get<boolean>(url).catch((error) => {
      console.error('Error checking tool access:', error)
      return { ...envelopeError(error, 'Failed to check tool access'), data: false }
    })
  },

  // === Instructors ===

  // Get training instructors
  getTrainingInstructors(query?: TrainingQuery): Promise<ApiResponse<TrainingInstructor[]>> {
    return apiClient.get<TrainingInstructor[]>('/training/instructors', query).catch((error) => {
      console.error('Error fetching training instructors:', error)
      return {
        ...envelopeError(error, 'Failed to fetch training instructors'),
        data: [],
      }
    })
  },

  // Certify instructor (admin only)
  certifyInstructor(data: CertifyInstructorRequest): Promise<ApiResponse<TrainingInstructor>> {
    return apiClient.post<TrainingInstructor>('/training/instructors', data).catch((error) => {
      console.error('Error certifying instructor:', error)
      return envelopeError(error, 'Failed to certify instructor')
    })
  },

  // Revoke instructor certification (admin only)
  revokeInstructorCertification(instructorId: string): Promise<ApiResponse<void>> {
    return apiClient.delete<void>(`/training/instructors/${instructorId}`).catch((error) => {
      console.error('Error revoking instructor certification:', error)
      return envelopeError(error, 'Failed to revoke instructor certification')
    })
  },
}

// cmi5 training modules. JSON calls go through the typed apiClient; the two
// binary calls (multipart import, zip export) go through apiClient.raw, which
// still carries the Bearer token but lets axios set the right Content-Type /
// responseType.
export const cmi5Api = {
  listCourses() {
    return apiClient.get<import('@/types').Cmi5Course[]>('/cmi5/courses')
  },
  getCourse(id: string) {
    return apiClient.get<import('@/types').Cmi5CourseWithAus>(`/cmi5/courses/${id}`)
  },
  deleteCourse(id: string) {
    return apiClient.delete<{ deleted: string }>(`/cmi5/courses/${id}`)
  },
  assignAu(courseId: string, auId: string, body: import('@/types').Cmi5AssignRequest) {
    return apiClient.post<import('@/types').Cmi5AssignableUnit>(
      `/cmi5/courses/${courseId}/aus/${auId}/assign`,
      body
    )
  },
  async importCourse(file: File): Promise<ApiResponse<import('@/types').Cmi5CourseWithAus>> {
    const form = new FormData()
    form.append('file', file)
    try {
      const res = await apiClient.raw.post('/cmi5/courses', form)
      return res.data as ApiResponse<import('@/types').Cmi5CourseWithAus>
    } catch (error) {
      return envelopeError<import('@/types').Cmi5CourseWithAus>(error, 'Failed to import package')
    }
  },
  async exportCourse(id: string): Promise<Blob> {
    const res = await apiClient.raw.get(`/cmi5/courses/${id}/export`, {
      responseType: 'blob',
    })
    return res.data as Blob
  },
  listMyModules() {
    return apiClient.get<import('@/types').Cmi5LearnerModule[]>('/cmi5/modules')
  },
  launch(auId: string) {
    return apiClient.post<import('@/types').Cmi5LaunchResponse>(`/cmi5/aus/${auId}/launch`)
  },
}

/**
 * Refresh the wiki's or the site's pages from their Git repositories (#306:
 * the wiki and site modules' dashboard cards). Raw fetch rather than
 * apiClient, as the dashboard always did: the card reads the server's own
 * `message` on success, which the envelope helper does not keep. Each path is
 * a literal on its own `fetch(` line, so checks/tests/route_parity.rs sees it.
 */
const PAGES_REFRESH: RequestInit = {
  method: 'POST',
  // #135: authenticate via the httpOnly session cookie, not a JS-held token.
  credentials: 'include',
  headers: { 'Content-Type': 'application/json' },
}
export const pagesAdminApi = {
  refreshWiki: () => fetch('/api/admin/pages/wiki/refresh', PAGES_REFRESH),
  refreshSite: () => fetch('/api/admin/pages/site/refresh', PAGES_REFRESH),
}
