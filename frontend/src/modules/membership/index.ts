// Membership dues (#269) as a module (#306): its admin page, the dashboard card
// that leads to it, and the member's onboarding page (#298). Switched on by
// `[membership] enabled` in the server's config.

import type { AppModule } from '../registry'

export const membership: AppModule = {
  id: 'membership',
  enabled: (config) => !!config?.membership?.enabled,
  routes: [
    {
      path: '/admin/membership',
      name: 'admin-membership',
      component: () => import('@/components/MembershipManagement.vue'),
      meta: { requiresAuth: true, requiredPermission: 'admin.access' },
    },
    {
      // #298: the space's onboarding course, and where to sign. Onboarding is
      // membership's gate, so a server without membership has no such page.
      path: '/onboarding',
      name: 'onboarding',
      component: () => import('@/views/OnboardingView.vue'),
      meta: { requiresAuth: true },
    },
  ],
  adminCards: [
    {
      id: 'membership',
      permission: 'admin.access',
      load: () => import('./AdminCard.vue'),
    },
  ],
  profileCards: [
    {
      id: 'membership',
      placement: 'body',
      load: () => import('@/components/MembershipCard.vue'),
    },
  ],
}
