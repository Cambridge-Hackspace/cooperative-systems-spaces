// Membership dues (#269) as a module (#306): its admin page and the dashboard card
// that leads to it. Switched on by `[membership] enabled` in the server's config.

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
