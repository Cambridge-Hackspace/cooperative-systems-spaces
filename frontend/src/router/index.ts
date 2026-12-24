import { createRouter, createWebHistory } from 'vue-router'
import { useAuthStore } from '@/stores/auth'
import { UserRole } from '@/types'

const router = createRouter({
  history: createWebHistory('/'),
  routes: [
    {
      path: '/',
      name: 'home',
      component: () => import('@/views/HomeView.vue'),
    },
    {
      path: '/about',
      name: 'about',
      component: () => import('@/views/AboutView.vue'),
    },
    {
      path: '/contact',
      name: 'contact',
      component: () => import('@/views/ContactView.vue'),
    },
    {
      path: '/platform',
      name: 'platform',
      component: () => import('@/views/PlatformView.vue'),
    },
    {
      path: '/join',
      name: 'join',
      component: () => import('@/views/JoinView.vue'),
    },
    {
      path: '/events',
      name: 'events',
      component: () => import('@/views/EventsView.vue'),
    },
    {
      path: '/directions',
      name: 'directions',
      component: () => import('@/views/DirectionsView.vue'),
    },
    {
      path: '/terms',
      name: 'terms',
      component: () => import('@/views/TermsView.vue'),
    },
    {
      path: '/privacy',
      name: 'privacy',
      component: () => import('@/views/PrivacyView.vue'),
    },
    {
      path: '/501c3',
      name: 'nonprofit',
      component: () => import('@/views/NonProfitView.vue'),
    },
    {
      path: '/login',
      name: 'login',
      component: () => import('@/views/LoginView.vue'),
      meta: {
        requiresGuest: true,
      },
    },
    {
      path: '/register',
      name: 'register',
      component: () => import('@/views/RegisterView.vue'),
      meta: {
        requiresGuest: true,
      },
    },
    {
      path: '/forgot-password',
      name: 'forgot-password',
      component: () => import('@/views/ForgotPasswordView.vue'),
      meta: {
        requiresGuest: true,
      },
    },
    {
      // No meta at all, deliberately -- not even requiresGuest.
      //
      // These two are reached by opening a link from an email, and the person
      // doing that may well still have a live session in that browser. Under
      // requiresGuest the navigation guard would bounce them to the home page,
      // and the emailed link would appear to do nothing whatsoever.
      path: '/reset-password',
      name: 'reset-password',
      component: () => import('@/views/ResetPasswordView.vue'),
    },
    {
      path: '/verify-email',
      name: 'verify-email',
      component: () => import('@/views/VerifyEmailView.vue'),
    },
    {
      path: '/profile/mfa',
      name: 'profile-mfa',
      component: () => import('@/components/MfaSettings.vue'),
      meta: {
        requiresAuth: true,
      },
    },
    {
      path: '/profile/card',
      name: 'profile-card',
      component: () => import('@/views/CardSetupView.vue'),
      meta: {
        requiresAuth: true,
      },
    },
    {
      // #226: how messages from other apps reach this member.
      path: '/profile/notifications',
      name: 'profile-notifications',
      component: () => import('@/views/NotificationSettingsView.vue'),
      meta: {
        requiresAuth: true,
      },
    },
    {
      path: '/profile/password',
      name: 'profile-password',
      component: () => import('@/views/PasswordChangeView.vue'),
      meta: {
        requiresAuth: true,
      },
    },
    {
      path: '/profile/:userId?',
      name: 'profile',
      component: () => import('@/views/ProfileView.vue'),
      meta: {
        requiresAuth: true,
      },
    },
    {
      path: '/admin',
      name: 'admin',
      component: () => import('@/views/AdminView.vue'),
      meta: {
        requiresAuth: true,
        requiredRole: UserRole.Admin,
      },
    },
    {
      path: '/admin/roster',
      name: 'admin-roster',
      component: () => import('@/views/RosterView.vue'),
      meta: {
        requiresAuth: true,
        requiredRole: UserRole.Staff,
      },
    },
    {
      // Permission-gated (alerts.view), not role-gated: the view refuses on
      // its own and the nav link follows the same key.
      path: '/alerts',
      name: 'alerts',
      component: () => import('@/views/AlertFeedView.vue'),
      meta: {
        requiresAuth: true,
      },
    },
    {
      path: '/admin/audit',
      name: 'admin-audit',
      component: () => import('@/views/AuditView.vue'),
      meta: {
        requiresAuth: true,
        requiredRole: UserRole.Admin,
      },
    },
    {
      path: '/admin/rbac',
      name: 'admin-rbac',
      component: () => import('@/views/RolesAdminView.vue'),
      meta: {
        requiresAuth: true,
        requiredRole: UserRole.Admin,
      },
    },
    {
      path: '/admin/devices',
      name: 'admin-devices',
      component: () => import('@/components/DeviceManagement.vue'),
      meta: {
        requiresAuth: true,
        requiredRole: UserRole.Admin,
      },
    },
    {
      path: '/admin/webhooks',
      name: 'admin-webhooks',
      component: () => import('@/components/WebhookManagement.vue'),
      meta: {
        requiresAuth: true,
        requiredRole: UserRole.Admin,
      },
    },
    {
      path: '/admin/cmi5',
      name: 'admin-cmi5',
      component: () => import('@/components/Cmi5Management.vue'),
      meta: {
        requiresAuth: true,
        requiredRole: UserRole.Admin,
      },
    },
    {
      // #296: sign the documents a signing step asks for.
      path: '/sign/:stepId',
      name: 'sign-documents',
      component: () => import('@/views/SignDocumentsView.vue'),
      meta: {
        requiresAuth: true,
      },
    },
    {
      // #296: a signed copy -- the member's own, or anyone's for an admin.
      path: '/signatures/:id',
      name: 'signed-copy',
      component: () => import('@/views/SignedCopyView.vue'),
      meta: {
        requiresAuth: true,
      },
    },
    {
      path: '/modules',
      name: 'my-modules',
      component: () => import('@/views/Cmi5ModulesView.vue'),
      meta: {
        requiresAuth: true,
      },
    },
    {
      path: '/modules/:auId/play',
      name: 'cmi5-player',
      component: () => import('@/views/Cmi5PlayerView.vue'),
      meta: {
        requiresAuth: true,
      },
    },
    {
      path: '/admin/profile-config',
      name: 'admin-profile-config',
      component: () => import('@/components/ProfileConfigAdmin.vue'),
      meta: {
        requiresAuth: true,
        requiredRole: UserRole.Admin,
      },
    },
    {
      // #225: the apps that may sign members in through CS:S.
      path: '/admin/apps',
      name: 'admin-apps',
      component: () => import('@/components/OAuthAppsManagement.vue'),
      meta: {
        requiresAuth: true,
        requiredRole: UserRole.Admin,
      },
    },
    {
      // #256 part 6: the visits made at the kiosks, and the record of one.
      path: '/admin/visitors/visits',
      name: 'admin-visits',
      component: () => import('@/views/VisitsView.vue'),
      meta: { requiresAuth: true, requiredRole: UserRole.Admin },
    },
    {
      path: '/admin/visitors/visits/:id',
      name: 'admin-visit',
      component: () => import('@/views/VisitRecordView.vue'),
      meta: { requiresAuth: true, requiredRole: UserRole.Admin },
    },
    {
      // #256: the visitor kiosk's own screen. Signed in as a paired device,
      // never as a member, and shown without the site's navigation.
      path: '/visitor-kiosk',
      name: 'visitor-kiosk',
      component: () => import('@/views/VisitorKioskView.vue'),
      meta: { bare: true },
    },
    {
      // #256: the documents visitors read and agree to at the visitor kiosk.
      path: '/admin/visitors',
      name: 'admin-visitors',
      component: () => import('@/components/VisitorDocumentsManagement.vue'),
      meta: {
        requiresAuth: true,
        requiredRole: UserRole.Admin,
      },
    },
    {
      // #225: an app asked CS:S to sign this member in. Signed-out visitors are
      // sent to /login and brought back here.
      path: '/oauth/consent/:id',
      name: 'oauth-consent',
      component: () => import('@/views/OAuthConsentView.vue'),
      meta: { requiresAuth: true },
    },
    {
      // #225: an app asked CS:S to sign the member out.
      path: '/oauth/logout',
      name: 'oauth-logout',
      component: () => import('@/views/OAuthLogoutView.vue'),
    },
    {
      path: '/admin/groupsio',
      name: 'admin-groupsio',
      component: () => import('@/components/GroupsioManagement.vue'),
      meta: {
        requiresAuth: true,
        requiredRole: UserRole.Admin,
      },
    },
    {
      path: '/admin/membership',
      name: 'admin-membership',
      component: () => import('@/components/MembershipManagement.vue'),
      meta: {
        requiresAuth: true,
        requiredRole: UserRole.Admin,
      },
    },
    {
      path: '/admin/tool-billing',
      name: 'admin-tool-billing',
      component: () => import('@/components/ToolBillingManagement.vue'),
      meta: {
        requiresAuth: true,
        requiredRole: UserRole.Admin,
      },
    },
    {
      path: '/admin/doors',
      redirect: { name: 'admin-facility', query: { tab: 'doors' } },
    },
    {
      path: '/admin/facility',
      name: 'admin-facility',
      component: () => import('@/components/FacilityManagement.vue'),
      meta: {
        requiresAuth: true,
        requiredRole: UserRole.Admin,
      },
    },
    {
      path: '/admin/nfc-provisioning',
      name: 'admin-nfc-provisioning',
      component: () => import('@/components/NfcDeviceProvisioning.vue'),
      meta: {
        requiresAuth: true,
        requiredRole: UserRole.Admin,
      },
    },
    {
      path: '/admin/home-links',
      name: 'admin-home-links',
      component: () => import('@/components/HomeLinkManagement.vue'),
      meta: {
        requiresAuth: true,
        requiredRole: UserRole.Admin,
      },
    },
    // Backward-compatible deep links — redirect into the combined Facility page.
    {
      path: '/admin/places',
      redirect: { name: 'admin-facility', query: { tab: 'places' } },
    },
    {
      path: '/door/:id/checkin',
      name: 'door-checkin',
      component: () => import('@/views/DoorCheckinView.vue'),
      meta: {
        requiresAuth: true,
      },
    },
    {
      path: '/tools',
      name: 'tools',
      component: () => import('@/views/ToolsView.vue'),
      meta: {
        requiresAuth: true,
      },
    },
    {
      path: '/training',
      name: 'training',
      component: () => import('@/views/TrainingView.vue'),
      meta: {
        requiresAuth: true,
        requiredRole: UserRole.Staff,
      },
    },
    {
      path: '/users',
      name: 'users',
      component: () => import('@/views/UsersView.vue'),
      meta: {
        requiresAuth: true,
        requiredRole: UserRole.Staff,
      },
    },
    {
      path: '/users/:userId',
      name: 'user-detail',
      component: () => import('@/views/ProfileView.vue'),
      meta: {
        requiresAuth: true,
      },
    },
    {
      path: '/wiki/:slug(.*)*',
      name: 'wiki',
      component: () => import('@/views/WikiView.vue'),
    },
    {
      path: '/page/:slug(.*)*',
      name: 'site',
      component: () => import('@/views/SiteView.vue'),
    },
    {
      path: '/:pathMatch(.*)*',
      name: 'not-found',
      component: () => import('@/views/NotFoundView.vue'),
    },
  ],
})

// Navigation guard for authentication and authorization
router.beforeEach(async (to) => {
  const authStore = useAuthStore()

  // Initialize auth store if needed
  if (!authStore.initialized) {
    await authStore.initialize()
  }

  const requiresAuth = to.matched.some((record) => record.meta.requiresAuth)
  const requiresGuest = to.matched.some((record) => record.meta.requiresGuest)
  const requiredRole = to.matched.find((record) => record.meta.requiredRole)?.meta.requiredRole as
    UserRole | undefined

  // Handle guest-only routes (login, register)
  if (requiresGuest && authStore.isAuthenticated) {
    return { name: 'home' }
  }

  // Handle authentication requirement
  if (requiresAuth && !authStore.isAuthenticated) {
    return {
      name: 'login',
      query: { redirect: to.fullPath },
    }
  }

  // Handle role-based access control
  if (requiredRole && authStore.user) {
    const userRole = authStore.user.role

    // Check if user has required role or higher
    const roleHierarchy: Record<string, number> = {
      guest: 1,
      historical: 2,
      active: 3,
      staff: 4,
      admin: 5,
    }

    const userRoleString = String(userRole).toLowerCase()
    const requiredRoleString = String(requiredRole).toLowerCase()

    const userLevel = roleHierarchy[userRoleString] || 0
    const requiredLevel = roleHierarchy[requiredRoleString] || 0

    if (userLevel < requiredLevel) {
      return { name: 'home' }
    }
  }

  // Handle profile routes
  if (to.name === 'profile' && !to.params.userId) {
    // Redirect /profile to /profile/me for current user
    return { name: 'profile', params: { userId: 'me' } }
  }

  return true
})

export default router
