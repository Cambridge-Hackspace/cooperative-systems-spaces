// The site's own pages as a module (#306): the pages, their place in the navigation
// (where `[pages] site_link` puts it), and the dashboard card that refreshes
// them from their Git repository. Switched on by `[pages] site_enabled`.

import { linkInNav } from '@/stores/config'
import type { AppModule } from '../registry'

export const site: AppModule = {
  id: 'site',
  enabled: (config) => !!config?.pages?.site_enabled,
  routes: [
    {
      path: '/page/:slug(.*)*',
      name: 'site',
      component: () => import('@/views/SiteView.vue'),
    },
  ],
  navEntries: [
    {
      id: 'site',
      label: 'Pages',
      to: '/page',
      routeName: 'site',
      shown: (config) => linkInNav(config?.pages?.site_link),
    },
  ],
  adminCards: [{ id: 'site', permission: 'admin.access', load: () => import('./AdminCard.vue') }],
}
