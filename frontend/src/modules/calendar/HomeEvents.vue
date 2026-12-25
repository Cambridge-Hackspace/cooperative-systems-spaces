<template>
  <!-- The coming events on the home page (#306: the calendar module's slot). -->
  <div class="mt-16" data-test="home-events">
    <CalendarEvents :timezone="siteTimezone" />
  </div>
</template>

<script setup lang="ts">
import { computed } from 'vue'
import { useConfigStore } from '@/stores/config'
import CalendarEvents from '@/components/CalendarEvents.vue'

const configStore = useConfigStore()
/** Event times belong to the building, not to whoever is reading the page. */
const siteTimezone = computed(() => configStore.siteTimezone())
</script>
