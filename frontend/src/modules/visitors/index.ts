// The visitor kiosk (#256) as a module (#306): the kiosk's own screen, the
// documents visitors agree to, the visits recorded, and the admin card that
// leads to them. Switched on by `[visitors] enabled` in the server's config.

import type { AppModule } from '../registry'

export const visitors: AppModule = {
  id: 'visitors',
  enabled: (config) => !!config?.visitors?.enabled,
  routes: [
    {
      // The visits made at the kiosks, and the record of one.
      path: '/admin/visitors/visits',
      name: 'admin-visits',
      component: () => import('@/views/VisitsView.vue'),
      meta: { requiresAuth: true, requiredPermission: 'admin.access' },
    },
    {
      path: '/admin/visitors/visits/:id',
      name: 'admin-visit',
      component: () => import('@/views/VisitRecordView.vue'),
      meta: { requiresAuth: true, requiredPermission: 'admin.access' },
    },
    {
      // The visitor kiosk's own screen. Signed in as a paired device, never as
      // a member, and shown without the site's navigation.
      path: '/visitor-kiosk',
      name: 'visitor-kiosk',
      component: () => import('@/views/VisitorKioskView.vue'),
      meta: { bare: true },
    },
    {
      // The documents visitors read and agree to at the visitor kiosk.
      path: '/admin/visitors',
      name: 'admin-visitors',
      component: () => import('@/components/VisitorDocumentsManagement.vue'),
      meta: { requiresAuth: true, requiredPermission: 'admin.access' },
    },
  ],
  adminCards: [
    {
      id: 'visitors',
      permission: 'admin.access',
      load: () => import('./AdminCard.vue'),
    },
  ],
  profileCards: [
    {
      id: 'visitor-pass',
      placement: 'lead',
      load: () => import('@/components/VisitorPassCard.vue'),
    },
  ],
}
