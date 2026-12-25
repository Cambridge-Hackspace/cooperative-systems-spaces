// cmi5 training modules as a module (#306): the learner's list and player,
// the admin's package management, and their entries in the navigation.
// Switched on by `[cmi5] enabled`; off, the server refuses every cmi5 request,
// so there is nothing behind either entry.

import type { AppModule } from '../registry'

export const cmi5: AppModule = {
  id: 'cmi5',
  enabled: (config) => !!config?.cmi5?.enabled,
  routes: [
    {
      path: '/modules',
      name: 'my-modules',
      component: () => import('@/views/Cmi5ModulesView.vue'),
      meta: { requiresAuth: true },
    },
    {
      path: '/modules/:auId/play',
      name: 'cmi5-player',
      component: () => import('@/views/Cmi5PlayerView.vue'),
      meta: { requiresAuth: true },
    },
    {
      path: '/admin/cmi5',
      name: 'admin-cmi5',
      component: () => import('@/components/Cmi5Management.vue'),
      meta: { requiresAuth: true, requiredPermission: 'admin.access' },
    },
  ],
  navEntries: [
    {
      id: 'my-modules',
      label: 'My Modules',
      to: '/modules',
      routeName: 'my-modules',
      signedIn: true,
    },
    {
      id: 'training-modules',
      label: 'Training Modules',
      to: '/admin/cmi5',
      routeName: 'admin-cmi5',
      permission: 'admin.access',
      menu: 'admin',
    },
  ],
}
