// The Groups.io mailing-list sync as a module (#306): its admin page and the dashboard card
// that leads to it. Switched on by `[groupsio] enabled` in the server's config.

import type { AppModule } from '../registry'

export const groupsio: AppModule = {
  id: 'groupsio',
  enabled: (config) => !!config?.groupsio?.enabled,
  routes: [
    {
      path: '/admin/groupsio',
      name: 'admin-groupsio',
      component: () => import('@/components/GroupsioManagement.vue'),
      meta: { requiresAuth: true, requiredPermission: 'admin.access' },
    },
  ],
  adminCards: [
    {
      id: 'groupsio',
      permission: 'admin.access',
      load: () => import('./AdminCard.vue'),
    },
  ],
  profileCards: [
    {
      id: 'mailing-list',
      placement: 'body',
      load: () => import('@/components/MailingListCard.vue'),
    },
  ],
}
