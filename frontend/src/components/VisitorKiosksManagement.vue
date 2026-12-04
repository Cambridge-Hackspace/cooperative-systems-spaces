<template>
  <section class="mt-10" data-test="kiosks">
    <h2 class="text-2xl font-bold mb-1">Kiosks</h2>
    <p class="text-base-content/70 mb-4">
      A kiosk is the screen visitors sign in on: any tablet or laptop with a browser. Open
      <code>{{ kioskUrl }}</code> on it, enter a pairing code from here, then choose it as the
      kiosk's display.
    </p>

    <div v-if="error" class="alert alert-error mb-4" role="alert" data-test="kiosk-error">
      <span>{{ error }}</span>
    </div>

    <form class="flex flex-wrap gap-2 mb-4" data-test="kiosk-create" @submit.prevent="create">
      <input
        id="kiosk-name"
        v-model="newName"
        class="input input-bordered"
        placeholder="Front door"
        required
      />
      <button class="btn btn-primary" type="submit">Add a kiosk</button>
      <button type="button" class="btn" data-test="pair-code" @click="makeCode">
        Make a pairing code
      </button>
    </form>
    <div v-if="code" class="alert alert-info mb-4" data-test="code">
      <span>
        Pairing code <strong>{{ code }}</strong
        >, good for a day. Enter it on the screen at <code>{{ kioskUrl }}</code
        >.
      </span>
    </div>

    <p v-if="kiosks.length === 0" class="text-base-content/60" data-test="no-kiosks">
      No kiosks yet.
    </p>
    <div v-for="k in kiosks" :key="k.id" class="card bg-base-100 shadow mb-3">
      <div class="card-body" :data-test="`kiosk-${k.id}`">
        <h3 class="card-title">{{ k.name }}</h3>
        <label class="label cursor-pointer justify-start gap-2">
          <input
            type="checkbox"
            class="checkbox checkbox-sm"
            :checked="k.take_photo"
            :data-test="`photo-${k.id}`"
            @change="setPhoto(k, $event.target as HTMLInputElement)"
          />
          <span class="label-text">
            Take a security photo when a visitor signs in (needs the photo notice document)
          </span>
        </label>
        <label class="flex flex-wrap items-center gap-2 text-sm">
          <span>The member being visited taps their card:</span>
          <select
            class="select select-bordered select-sm"
            :value="k.host_tap"
            :data-test="`host-${k.id}`"
            @change="setHostTap(k, $event.target as HTMLSelectElement)"
          >
            <option value="off">no</option>
            <option value="optional">if there is one</option>
            <option value="required">always</option>
          </select>
        </label>
        <p v-if="displayOf(k)" class="text-sm" data-test="display">
          Display: {{ deviceName(displayOf(k)!.device_id) }}
          <button class="btn btn-xs ml-2" @click="unbind(displayOf(k)!.id)">Remove</button>
        </p>
        <div v-else class="flex flex-wrap items-center gap-2 text-sm">
          <span>No display yet.</span>
          <select
            v-model="chosen[k.id]"
            class="select select-bordered select-sm"
            :data-test="`choose-${k.id}`"
          >
            <option value="">Choose a paired screen…</option>
            <option v-for="d in freeScreens" :key="d.id" :value="d.id">{{ d.name }}</option>
          </select>
          <button
            class="btn btn-sm"
            :disabled="!chosen[k.id]"
            :data-test="`bind-${k.id}`"
            @click="bind(k)"
          >
            Use it
          </button>
        </div>
      </div>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed, onMounted, reactive, ref } from 'vue'
import { visitorKiosksApi } from '@/utils/api'
import type { DeviceBinding, SpaceDeviceSummary, VisitorKiosk } from '@/types'

const kiosks = ref<VisitorKiosk[]>([])
const devices = ref<SpaceDeviceSummary[]>([])
const bindings = ref<DeviceBinding[]>([])
const chosen = reactive<Record<string, string>>({})
const newName = ref('')
const code = ref('')
const error = ref('')
const kioskUrl = `${window.location.origin}/visitor-kiosk`

const kioskBindings = computed(() => bindings.value.filter((b) => b.role === 'kiosk'))
/** Screens paired as kiosk displays and not yet any kiosk's. */
const freeScreens = computed(() =>
  devices.value.filter(
    (d) => d.roles.includes('kiosk') && !kioskBindings.value.some((b) => b.device_id === d.id)
  )
)
const displayOf = (k: VisitorKiosk) => kioskBindings.value.find((b) => b.resource_id === k.id)
const deviceName = (id: string) => devices.value.find((d) => d.id === id)?.name ?? id

async function load() {
  const [k, d, b] = await Promise.all([
    visitorKiosksApi.list(),
    visitorKiosksApi.devices(),
    visitorKiosksApi.bindings(),
  ])
  if (k.success && k.data) kiosks.value = k.data
  else error.value = k.error || 'The kiosks could not be loaded'
  if (d.success && d.data) devices.value = d.data
  if (b.success && b.data) bindings.value = b.data
}

async function create() {
  const r = await visitorKiosksApi.create(newName.value.trim())
  if (r.success && r.data) {
    kiosks.value = [...kiosks.value, r.data]
    newName.value = ''
    error.value = ''
  } else {
    error.value = r.error || 'The kiosk was not added'
  }
}

async function makeCode() {
  const r = await visitorKiosksApi.invite()
  if (r.success && r.data) {
    code.value = r.data.device_code
    error.value = ''
  } else {
    error.value = r.error || 'No pairing code was made'
  }
}

async function bind(k: VisitorKiosk) {
  const device = chosen[k.id]
  if (!device) return
  const r = await visitorKiosksApi.bindDisplay(k.id, device, `${k.name} display`)
  if (r.success && r.data) {
    bindings.value = [...bindings.value, r.data]
    error.value = ''
  } else {
    error.value = r.error || 'The screen was not made the display'
  }
}

async function setPhoto(k: VisitorKiosk, box: HTMLInputElement) {
  const r = await visitorKiosksApi.update(k.id, { take_photo: box.checked })
  if (r.success && r.data) {
    const updated = r.data
    kiosks.value = kiosks.value.map((x) => (x.id === updated.id ? updated : x))
    error.value = ''
  } else {
    error.value = r.error || 'The kiosk was not changed'
    // The box shows what the server holds, not what was clicked: the value
    // bound to it did not change, so nothing else would put it back.
    box.checked = k.take_photo
  }
}

async function setHostTap(k: VisitorKiosk, box: HTMLSelectElement) {
  const r = await visitorKiosksApi.update(k.id, { host_tap: box.value })
  if (r.success && r.data) {
    const updated = r.data
    kiosks.value = kiosks.value.map((x) => (x.id === updated.id ? updated : x))
    error.value = ''
  } else {
    // Nothing to put back by hand: the re-render this error causes sets a
    // select's value from what it is bound to, the server's answer.
    error.value = r.error || 'The kiosk was not changed'
  }
}

async function unbind(id: string) {
  const r = await visitorKiosksApi.unbind(id)
  if (r.success) {
    bindings.value = bindings.value.filter((b) => b.id !== id)
    error.value = ''
  } else {
    error.value = r.error || 'The display was not removed'
  }
}

onMounted(load)
</script>
