// Metered tool billing as a module (#306): its admin page and the dashboard card
// that leads to it. Switched on by `[tool_billing] enabled` in the server's config.

import type { AppModule } from '../registry'

export const toolBilling: AppModule = {
  id: 'tool-billing',
  enabled: (config) => !!config?.tool_billing?.enabled,
  routes: [
    {
      path: '/admin/tool-billing',
      name: 'admin-tool-billing',
      component: () => import('@/components/ToolBillingManagement.vue'),
      meta: { requiresAuth: true, requiredPermission: 'admin.access' },
    },
  ],
  adminCards: [
    {
      id: 'tool-billing',
      permission: 'admin.access',
      load: () => import('./AdminCard.vue'),
    },
  ],
  profileCards: [
    {
      id: 'tool-billing',
      placement: 'body',
      load: () => import('@/components/ToolBillingCard.vue'),
    },
  ],
}
