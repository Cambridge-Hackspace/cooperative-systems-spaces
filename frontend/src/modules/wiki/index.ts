// The wiki as a module (#306): the pages, their place in the navigation
// (where `[pages] wiki_link` puts it), and the dashboard card that refreshes
// them from their Git repository. Switched on by `[pages] wiki_enabled`.

import { linkInNav } from '@/stores/config'
import type { AppModule } from '../registry'

export const wiki: AppModule = {
  id: 'wiki',
  enabled: (config) => !!config?.pages?.wiki_enabled,
  routes: [
    {
      path: '/wiki/:slug(.*)*',
      name: 'wiki',
      component: () => import('@/views/WikiView.vue'),
    },
  ],
  navEntries: [
    {
      id: 'wiki',
      label: 'Wiki',
      to: '/wiki',
      routeName: 'wiki',
      shown: (config) => linkInNav(config?.pages?.wiki_link),
    },
  ],
  adminCards: [{ id: 'wiki', permission: 'admin.access', load: () => import('./AdminCard.vue') }],
}
