// The space's calendar as a module (#306): the events page, its place in the
// navigation, and the events list on the home page. Switched on by
// `[calendar] enabled` in the server's config; off, the server answers every
// events request with an empty list, so there is nothing to show.

import type { AppModule } from '../registry'

export const calendar: AppModule = {
  id: 'calendar',
  enabled: (config) => !!config?.calendar?.enabled,
  routes: [
    {
      path: '/events',
      name: 'events',
      component: () => import('@/views/EventsView.vue'),
    },
  ],
  navEntries: [{ id: 'events', label: 'Events', to: '/events', routeName: 'events', footer: true }],
  homeSlots: [{ id: 'events', load: () => import('./HomeEvents.vue') }],
}
