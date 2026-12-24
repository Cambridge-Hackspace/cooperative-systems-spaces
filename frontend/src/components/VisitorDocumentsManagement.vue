<template>
  <div class="container mx-auto p-4 max-w-5xl">
    <div class="text-sm breadcrumbs mb-2">
      <ul>
        <li><router-link to="/admin">Admin</router-link></li>
        <li>Visitors</li>
      </ul>
    </div>
    <div class="flex flex-wrap items-center justify-between gap-2 mb-1">
      <h1 class="text-3xl font-bold">Visitor documents</h1>
      <router-link to="/admin/visitors/visits" class="btn btn-sm" data-test="to-visits"
        >The visits</router-link
      >
    </div>
    <p class="text-base-content/70 mb-6">
      What guests read at the visitor kiosk: the expectations for guests, a liability waiver, image
      consent, or anything else. Each change of wording is saved as a new version and the old ones
      are kept, so what a visitor agreed to can always be shown.
    </p>

    <div v-if="error" class="alert alert-error mb-4" role="alert" data-test="error">
      <span>{{ error }}</span>
    </div>
    <div v-if="notice" class="alert alert-success mb-4" role="status" data-test="notice">
      <span>{{ notice }}</span>
    </div>

    <!-- Writing a new document, or new wording for one -->
    <div class="card bg-base-100 shadow mb-6">
      <form class="card-body" data-test="editor" @submit.prevent="save">
        <h2 class="card-title">
          {{ editing ? `New wording for ${editing.slug}` : 'Add a document' }}
        </h2>
        <div v-if="!editing" class="grid gap-4 md:grid-cols-3">
          <div class="form-control">
            <label class="label" for="doc-slug"><span class="label-text">Name</span></label>
            <input
              id="doc-slug"
              v-model="form.slug"
              class="input input-bordered"
              placeholder="waiver"
              required
            />
          </div>
          <div class="form-control">
            <label class="label" for="doc-days">
              <span class="label-text">Agree again after (days)</span>
            </label>
            <input
              id="doc-days"
              v-model="form.days"
              type="number"
              min="1"
              class="input input-bordered"
              placeholder="only when the wording changes"
            />
          </div>
          <div class="form-control">
            <label class="label" for="doc-position"><span class="label-text">Order</span></label>
            <input
              id="doc-position"
              v-model.number="form.position"
              type="number"
              class="input input-bordered"
            />
          </div>
          <div class="form-control">
            <label class="label" for="doc-audience"
              ><span class="label-text">Who reads it</span></label
            >
            <select id="doc-audience" v-model="form.audience" class="select select-bordered">
              <option v-for="a in AUDIENCES" :key="a.value" :value="a.value">{{ a.label }}</option>
            </select>
          </div>
          <label
            v-if="form.audience !== 'visitors'"
            class="label cursor-pointer gap-2 md:col-span-2"
          >
            <input id="doc-sign-again" v-model="form.signAgain" type="checkbox" class="checkbox" />
            <span class="label-text"
              >When the wording changes, every member signs the new version</span
            >
          </label>
        </div>
        <div class="grid gap-4 md:grid-cols-3">
          <div class="form-control md:col-span-2">
            <label class="label" for="doc-title"><span class="label-text">Title</span></label>
            <input id="doc-title" v-model="form.title" class="input input-bordered" required />
          </div>
          <div class="form-control">
            <label class="label" for="doc-kind"
              ><span class="label-text">Visitors must</span></label
            >
            <select id="doc-kind" v-model="form.kind" class="select select-bordered">
              <option v-for="k in KINDS" :key="k.kind" :value="k.kind">{{ k.label }}</option>
            </select>
          </div>
        </div>
        <div class="form-control">
          <label class="label" for="doc-body">
            <span class="label-text">Text, in Markdown</span>
          </label>
          <textarea
            id="doc-body"
            v-model="form.body"
            class="textarea textarea-bordered font-mono"
            rows="10"
            required
          ></textarea>
        </div>
        <div v-if="previewHtml !== null" class="border rounded p-4" data-test="preview">
          <p class="text-xs text-base-content/60 mb-2">As the kiosk will show it:</p>
          <!-- Rendered by the server with comrak, raw HTML never passed through:
               see frontend/tests/structure/markdown-rendering.spec.ts. -->
          <!-- eslint-disable-next-line vue/no-v-html -->
          <div class="prose max-w-none" v-html="previewHtml"></div>
        </div>
        <div class="card-actions justify-end">
          <button v-if="editing" type="button" class="btn" data-test="cancel" @click="reset">
            Cancel
          </button>
          <button type="button" class="btn" data-test="preview-button" @click="preview">
            Preview
          </button>
          <button class="btn btn-primary" type="submit" :disabled="saving" data-test="save">
            {{ editing ? 'Publish the new wording' : 'Add it' }}
          </button>
        </div>
      </form>
    </div>

    <div v-if="loading" class="flex justify-center py-6">
      <span class="loading loading-spinner loading-lg"></span>
    </div>
    <p v-else-if="documents.length === 0" class="text-base-content/60" data-test="empty">
      No documents yet. Until there are some, the visitor kiosk has nothing to show.
    </p>
    <div v-else class="space-y-4">
      <div
        v-for="doc in documents"
        :key="doc.id"
        class="card bg-base-100 shadow"
        :data-test="`doc-${doc.slug}`"
      >
        <div class="card-body">
          <div class="flex flex-wrap items-center gap-2">
            <h3 class="card-title">{{ doc.current.title }}</h3>
            <span class="badge badge-ghost">{{ doc.slug }}</span>
            <span class="badge badge-info">{{ kindLabel(doc.current.kind) }}</span>
            <span v-if="doc.retired_at" class="badge badge-warning">retired</span>
          </div>
          <div class="flex flex-wrap items-center gap-3 text-sm">
            <label class="flex items-center gap-2">
              <span>Who reads it</span>
              <select
                class="select select-bordered select-sm"
                :value="doc.audience"
                :data-test="`audience-${doc.slug}`"
                @change="setAudience(doc, ($event.target as HTMLSelectElement).value)"
              >
                <option v-for="a in AUDIENCES" :key="a.value" :value="a.value">
                  {{ a.label }}
                </option>
              </select>
            </label>
            <label v-if="doc.audience !== 'visitors'" class="flex items-center gap-2">
              <input
                type="checkbox"
                class="checkbox checkbox-sm"
                :checked="doc.members_sign_again"
                :data-test="`sign-again-${doc.slug}`"
                @change="
                  setDocument(doc, {
                    members_sign_again: ($event.target as HTMLInputElement).checked,
                  })
                "
              />
              <span>Members sign each new version again</span>
            </label>
          </div>
          <p class="text-sm">
            Version {{ doc.current.version }}, published {{ when(doc.current.created_at) }}.
            {{
              doc.agreement_days
                ? `Visitors agree again after ${doc.agreement_days} days.`
                : 'Visitors agree again only when the wording changes.'
            }}
          </p>
          <div class="card-actions justify-end">
            <button class="btn btn-sm" :data-test="`edit-${doc.slug}`" @click="startEditing(doc)">
              Change the wording
            </button>
            <button
              class="btn btn-sm"
              :data-test="`history-${doc.slug}`"
              @click="toggleHistory(doc)"
            >
              {{ history[doc.id] ? 'Hide versions' : 'Versions' }}
            </button>
            <button
              class="btn btn-sm"
              :data-test="`retire-${doc.slug}`"
              @click="setRetired(doc, !doc.retired_at)"
            >
              {{ doc.retired_at ? 'Show it again' : 'Retire' }}
            </button>
          </div>
          <ul
            v-if="history[doc.id]"
            class="text-sm mt-2 space-y-1"
            :data-test="`versions-${doc.slug}`"
          >
            <li v-for="v in history[doc.id]" :key="v.id">
              Version {{ v.version }}, {{ when(v.created_at) }}: {{ v.title }}
              <code class="text-xs" :title="v.sha256">{{ v.sha256.slice(0, 12) }}</code>
            </li>
          </ul>
        </div>
      </div>
    </div>

    <VisitorKiosksManagement />
  </div>
</template>

<script setup lang="ts">
import { onMounted, reactive, ref } from 'vue'
import { visitorDocumentsApi } from '@/utils/api'
import VisitorKiosksManagement from '@/components/VisitorKiosksManagement.vue'
import type {
  DocumentAudience,
  VisitorDocument,
  VisitorDocumentKind,
  VisitorDocumentUpdate,
  VisitorDocumentVersion,
} from '@/types'

// #296: the pool serves the visitor kiosk and the documents members sign.
const AUDIENCES: { value: DocumentAudience; label: string }[] = [
  { value: 'visitors', label: 'Visitors, at the kiosk' },
  { value: 'members', label: 'Members, to sign' },
  { value: 'both', label: 'Both' },
]

const KINDS: { kind: VisitorDocumentKind; label: string }[] = [
  { kind: 'required', label: 'agree to go on' },
  { kind: 'choice', label: 'answer yes or no' },
  { kind: 'notice', label: 'read it (nothing asked)' },
]

const documents = ref<VisitorDocument[]>([])
const history = reactive<Record<string, VisitorDocumentVersion[] | undefined>>({})
const loading = ref(true)
const saving = ref(false)
const error = ref('')
const notice = ref('')
const previewHtml = ref<string | null>(null)
const editing = ref<VisitorDocument | null>(null)

const blank = () => ({
  slug: '',
  title: '',
  kind: 'required' as VisitorDocumentKind,
  body: '',
  days: '' as string | number,
  position: 0,
  audience: 'visitors' as DocumentAudience,
  signAgain: true,
})
const form = reactive(blank())

const kindLabel = (k: string) => KINDS.find((x) => x.kind === k)?.label ?? k
const when = (iso: string) => new Date(iso).toLocaleDateString('en-US', { dateStyle: 'medium' })

function reset() {
  Object.assign(form, blank())
  editing.value = null
  previewHtml.value = null
}

async function load() {
  loading.value = true
  const r = await visitorDocumentsApi.list()
  if (r.success && r.data) {
    documents.value = r.data
    error.value = ''
  } else {
    error.value = r.error || 'The documents could not be loaded'
  }
  loading.value = false
}

function startEditing(doc: VisitorDocument) {
  editing.value = doc
  form.title = doc.current.title
  form.kind = doc.current.kind
  form.body = doc.current.body_markdown
  previewHtml.value = null
  notice.value = ''
}

async function preview() {
  const r = await visitorDocumentsApi.preview(form.body)
  if (r.success && r.data) {
    previewHtml.value = r.data.html
    error.value = ''
  } else {
    error.value = r.error || 'The preview could not be made'
  }
}

async function save() {
  saving.value = true
  notice.value = ''
  if (editing.value) {
    const doc = editing.value
    const r = await visitorDocumentsApi.publish(doc.id, {
      title: form.title,
      kind: form.kind,
      body: form.body,
    })
    saving.value = false
    if (r.success && r.data) {
      notice.value = `Published version ${r.data.version} of ${doc.slug}. Visitors agree to it from now on.`
      reset()
      await load()
    } else {
      error.value = r.error || 'The new wording was not published'
    }
    return
  }
  const days = form.days === '' ? null : Number(form.days)
  const r = await visitorDocumentsApi.create({
    slug: form.slug.trim(),
    title: form.title,
    kind: form.kind,
    body: form.body,
    position: form.position,
    agreement_days: days,
    audience: form.audience,
    members_sign_again: form.signAgain,
  })
  saving.value = false
  if (r.success && r.data) {
    documents.value = [...documents.value, r.data].sort((a, b) => a.position - b.position)
    notice.value = `Added ${r.data.slug}.`
    reset()
    error.value = ''
  } else {
    error.value = r.error || 'The document was not added'
  }
}

async function toggleHistory(doc: VisitorDocument) {
  if (history[doc.id]) {
    history[doc.id] = undefined
    return
  }
  const r = await visitorDocumentsApi.versions(doc.id)
  if (r.success && r.data) {
    history[doc.id] = r.data
    error.value = ''
  } else {
    error.value = r.error || 'The versions could not be loaded'
  }
}

async function setDocument(doc: VisitorDocument, change: VisitorDocumentUpdate) {
  const r = await visitorDocumentsApi.update(doc.id, change)
  if (r.success && r.data) {
    const updated = r.data
    documents.value = documents.value.map((d) => (d.id === updated.id ? updated : d))
    error.value = ''
  } else {
    error.value = r.error || 'The document was not changed'
    await load()
  }
}

function setAudience(doc: VisitorDocument, value: string) {
  const a = AUDIENCES.find((x) => x.value === value)
  if (a) void setDocument(doc, { audience: a.value })
}

async function setRetired(doc: VisitorDocument, retired: boolean) {
  const r = await visitorDocumentsApi.update(doc.id, { retired })
  if (r.success && r.data) {
    const updated = r.data
    documents.value = documents.value.map((d) => (d.id === updated.id ? updated : d))
    error.value = ''
  } else {
    error.value = r.error || 'The document was not changed'
  }
}

onMounted(load)
</script>
