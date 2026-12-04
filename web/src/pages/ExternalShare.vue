<script setup lang="ts">
// Standalone public landing page for /s/:code (no internal company navigation shell).
import { computed, onMounted, onUnmounted, reactive, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRoute, useRouter } from 'vue-router'
import { LOCALES, setLocale, type Locale } from '../i18n'
import { applyTheme } from '../lib/session'
import { errorText } from '../lib/errors'
import {
  acceptPublicShare,
  deliverPublicShare,
  fetchPublicShare,
  publicAttachmentUrl,
  unlockPublicShare,
  uploadPublicShareFiles,
  type PublicEvent,
  type PublicShareResponse,
} from '../lib/shares'
import type { Spec } from '../lib/api'

const { t, locale } = useI18n()
const route = useRoute()
const router = useRouter()
const code = computed(() => String(route.params.code ?? ''))
const theme = ref(document.documentElement.dataset.theme ?? 'light')

const loading = ref(true)
const error = ref('')
const notice = ref('')
const data = ref<PublicShareResponse | null>(null)

const pin = ref('')
const unlocking = ref(false)
const busy = ref(false)

const ACTOR_STORAGE_KEY = 'cm.external_actor'
const actorName = ref('')
try {
  actorName.value = localStorage.getItem(ACTOR_STORAGE_KEY) ?? ''
} catch { /* ignore */ }
watch(actorName, (v) => {
  try { localStorage.setItem(ACTOR_STORAGE_KEY, v) } catch { /* ignore */ }
})

const subValue = reactive<Record<string, string>>({})
const noteText = ref('')
const acceptNote = ref('')
const uploadFiles = ref<File[]>([])
const fileInput = ref<HTMLInputElement | null>(null)

const MEDIA = ['image', 'audio', 'video', 'file']
const ACCEPT: Record<string, string> = { image: 'image/*', audio: 'audio/*', video: 'video/*', file: '*/*' }
const fmt = computed(
  () => new Intl.DateTimeFormat(locale.value, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' }),
)

// Inject noindex meta tag so search engines never index external share pages.
let robotsMeta: HTMLMetaElement | null = null
onMounted(() => {
  robotsMeta = document.createElement('meta')
  robotsMeta.name = 'robots'
  robotsMeta.content = 'noindex, nofollow'
  document.head.appendChild(robotsMeta)
  load()
})
onUnmounted(() => {
  robotsMeta?.remove()
})
watch(code, () => load())

function toggleTheme() {
  theme.value = theme.value === 'dark' ? 'light' : 'dark'
  applyTheme(theme.value as 'light' | 'dark')
}

async function load() {
  loading.value = true
  error.value = ''
  try {
    data.value = await fetchPublicShare(code.value)
  } catch (e) {
    data.value = null
    error.value = errorText(e, t)
  } finally {
    loading.value = false
  }
}

async function unlock() {
  error.value = ''
  unlocking.value = true
  try {
    await unlockPublicShare(code.value, pin.value.trim())
    pin.value = ''
    await load()
  } catch (e) {
    error.value = errorText(e, t)
  } finally {
    unlocking.value = false
  }
}

function goLogin() {
  router.push({ path: '/login', query: { next: `/s/${code.value}` } })
}

async function runAction(fn: () => Promise<unknown>) {
  error.value = ''
  notice.value = ''
  if (!actorName.value.trim()) {
    error.value = t('share.yourName')
    return
  }
  busy.value = true
  try {
    await fn()
    notice.value = t('share.submittedOk')
    await load()
  } catch (e) {
    error.value = errorText(e, t)
  } finally {
    busy.value = false
  }
}

const submitSpecValue = (s: Spec) =>
  runAction(async () => {
    await deliverPublicShare(code.value, {
      external_actor: actorName.value.trim(),
      spec_id: s.id,
      value: subValue[s.id] ?? '',
    })
    subValue[s.id] = ''
  })

const submitSpecFile = (s: Spec, e: Event) => {
  const input = e.target as HTMLInputElement
  const fs = [...(input.files ?? [])]
  if (!fs.length) return
  return runAction(async () => {
    await uploadPublicShareFiles(code.value, actorName.value.trim(), fs, s.id)
    input.value = ''
  })
}

function pickFiles(e: Event) {
  uploadFiles.value = [...((e.target as HTMLInputElement).files ?? [])]
}

const uploadGeneral = () =>
  runAction(async () => {
    await uploadPublicShareFiles(code.value, actorName.value.trim(), uploadFiles.value)
    uploadFiles.value = []
    if (fileInput.value) fileInput.value.value = ''
  })

const sendNote = () =>
  runAction(async () => {
    await deliverPublicShare(code.value, {
      external_actor: actorName.value.trim(),
      note: noteText.value.trim(),
    })
    noteText.value = ''
  })

const sendAccept = (decision: 'approved' | 'changes_requested') =>
  runAction(async () => {
    await acceptPublicShare(code.value, {
      external_actor: actorName.value.trim(),
      decision,
      note: acceptNote.value.trim(),
    })
    acceptNote.value = ''
  })

const projectStats = computed(() => {
  const items = data.value?.project?.items.filter((i) => i.kind === 'task') ?? []
  const done = items.filter((i) => i.status === 'done').length
  const pct = items.length ? Math.round((done / items.length) * 100) : 0
  return { total: items.length, done, pct }
})

function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`
  return `${(n / (1024 * 1024)).toFixed(1)} MB`
}

function evLabel(e: PublicEvent): string {
  const p = e.payload ?? {}
  if (e.kind === 'external_attachment_added') return t('share.ev_external_attachment_added', { name: String(p.name ?? '') })
  if (e.kind === 'external_deliverable_submitted') return t('share.ev_external_deliverable_submitted', { kind: t(`flow.k_${String(p.kind ?? 'file')}`) })
  if (e.kind === 'external_comment') return t('share.ev_external_comment', { note: String(p.note ?? '') })
  if (e.kind === 'external_acceptance') {
    const base = p.decision === 'approved' ? t('share.ev_external_acceptance_approved') : t('share.ev_external_acceptance_changes')
    return p.note ? `${base}：${String(p.note)}` : base
  }
  return e.kind
}
</script>

<template>
  <div class="ext-shell">
    <header class="ext-bar">
      <div class="row" style="align-items: center; gap: 10px">
        <span class="brand">{{ data?.share.tenant_name || t('brand') }}</span>
        <span v-if="data?.share" class="badge">{{ t(`share.scopeShort_${data.share.scope}`) }}</span>
      </div>
      <div class="row" style="gap: 8px">
        <select :value="locale" :aria-label="t('common.language')" @change="setLocale(($event.target as HTMLSelectElement).value as Locale)">
          <option v-for="l in LOCALES" :key="l.code" :value="l.code">{{ l.label }}</option>
        </select>
        <button type="button" @click="toggleTheme">{{ theme === 'dark' ? t('common.light') : t('common.dark') }}</button>
      </div>
    </header>

    <main class="ext-main stack">
      <p v-if="loading" class="card muted">{{ t('common.loading') }}</p>

      <section v-else-if="!data" class="card stack">
        <h1>{{ t('share.unavailableTitle') }}</h1>
        <p class="notice error" role="alert">{{ error }}</p>
      </section>

      <!-- PIN gate -->
      <section v-else-if="data.status === 'pin_required'" class="card stack narrow">
        <h1>{{ data.share.title || t('share.pinTitle') }}</h1>
        <p class="muted">{{ t('share.pinDesc') }}</p>
        <p v-if="error" class="notice error" role="alert">{{ error }}</p>
        <form class="stack" @submit.prevent="unlock">
          <label class="field">{{ t('share.pin') }}
            <input v-model="pin" required autofocus maxlength="16" :placeholder="t('share.pinPh')" />
          </label>
          <button class="primary" type="submit" :disabled="unlocking">{{ t('share.pinSubmit') }}</button>
        </form>
      </section>

      <!-- Login gate -->
      <section v-else-if="data.status === 'login_required'" class="card stack narrow">
        <h1>{{ data.share.title || t('share.loginTitle') }}</h1>
        <p class="muted">{{ t('share.loginDesc') }}</p>
        <div>
          <button class="primary" type="button" @click="goLogin">{{ t('share.loginBtn') }}</button>
        </div>
      </section>

      <!-- Authorized sanitized project view -->
      <template v-else-if="data.project">
        <section class="card stack">
          <div class="muted small">{{ data.project.key }} · {{ t('share.expiresAt', { t: fmt.format(new Date(data.share.expires_at)) }) }}</div>
          <h1>{{ data.share.title || data.project.name }}</h1>
          <p class="notice small">{{ t('share.readonlyBanner') }}</p>
          <p v-if="data.share.external_note" class="desc note-box">{{ data.share.external_note }}</p>
          <div class="stack" style="gap: 6px">
            <div class="row" style="justify-content: space-between">
              <strong>{{ t('share.overallProgress') }}</strong>
              <span>{{ projectStats.done }} / {{ projectStats.total }} ({{ projectStats.pct }}%)</span>
            </div>
            <div class="bar"><div class="bar-fill" :style="{ width: `${projectStats.pct}%` }" /></div>
          </div>
          <div v-if="data.project.planned_start || data.project.planned_end" class="muted small">
            {{ data.project.planned_start ?? '—' }} → {{ data.project.planned_end ?? '—' }}
          </div>
        </section>

        <section class="card stack">
          <div class="table-wrap">
            <table>
              <thead>
                <tr>
                  <th>{{ t('work.title') }}</th>
                  <th>{{ t('work.status') }}</th>
                  <th>{{ t('work.start') }} / {{ t('work.end') }}</th>
                  <th>{{ t('work.progress') }}</th>
                </tr>
              </thead>
              <tbody>
                <tr v-for="it in data.project.items" :key="it.id" :class="{ phaseRow: it.kind === 'phase' }">
                  <td :style="{ paddingLeft: it.parent_id ? '24px' : '8px' }">
                    <span v-if="it.kind === 'milestone'">◆ </span>
                    <strong v-if="it.kind === 'phase'">{{ it.title }}</strong>
                    <template v-else><span v-if="it.key" class="muted small">{{ it.key }} </span>{{ it.title }}</template>
                  </td>
                  <td><span class="badge" :class="{ accent: it.status === 'done' }">{{ t(`work.s_${it.status}`) }}</span></td>
                  <td class="muted small">{{ it.planned_start ?? '—' }} → {{ it.planned_end ?? '—' }}</td>
                  <td>{{ it.progress_pct }}%</td>
                </tr>
              </tbody>
            </table>
          </div>
        </section>
      </template>

      <!-- Authorized sanitized work-item view -->
      <template v-else-if="data.item">
        <section class="card stack">
          <div class="row" style="justify-content: space-between; align-items: center">
            <span class="muted small">{{ data.item.key ?? '' }} · {{ t(`work.s_${data.item.status}`) }}</span>
            <span class="muted small">{{ t('share.expiresAt', { t: fmt.format(new Date(data.share.expires_at)) }) }}</span>
          </div>
          <h1>{{ data.share.title || data.item.title }}</h1>
          <div v-if="data.item.planned_start || data.item.planned_end" class="muted small">
            {{ data.item.planned_start ?? '—' }} → {{ data.item.planned_end ?? '—' }} · {{ data.item.progress_pct }}%
          </div>
          <p class="notice small">
            {{
              data.share.scope === 'deliver'
                ? t('share.deliverBanner')
                : data.share.scope === 'accept'
                  ? t('share.acceptBanner')
                  : t('share.readonlyBanner')
            }}
          </p>
          <p v-if="!data.item.is_open && data.share.scope !== 'read'" class="notice warn small">
            {{ t('share.targetClosedMsg') }}
          </p>
          <p v-if="data.share.external_note" class="desc note-box">{{ data.share.external_note }}</p>
          <p v-if="notice" class="notice ok" role="status">{{ notice }}</p>
          <p v-if="error" class="notice error" role="alert">{{ error }}</p>
        </section>

        <!-- Identity bar for write scopes -->
        <section v-if="data.item.is_open && data.share.scope !== 'read'" class="card stack">
          <label class="field">{{ t('share.yourName') }}
            <input v-model="actorName" required maxlength="80" :placeholder="t('share.yourNamePh')" />
          </label>
        </section>

        <!-- Deliverables -->
        <section v-if="data.item.specs.length" class="card stack">
          <h2>{{ t('flow.deliverables') }}</h2>
          <article v-for="s in data.item.specs" :key="s.id" class="spec" :class="{ met: s.submitted >= s.min_count }">
            <div class="row" style="justify-content: space-between">
              <strong>{{ s.submitted >= s.min_count ? '✓' : '○' }} {{ t(`flow.k_${s.kind}`) }}<template v-if="s.min_count > 1"> ×{{ s.min_count }}</template></strong>
              <span class="muted small">{{ s.submitted }}/{{ s.min_count }}</span>
            </div>
            <p v-if="s.instructions" class="muted small desc">{{ s.instructions }}</p>
            <div v-if="data.item.is_open && data.share.scope === 'deliver'" class="row">
              <template v-if="MEDIA.includes(s.kind)">
                <input type="file" :accept="ACCEPT[s.kind]" :disabled="busy" @change="submitSpecFile(s, $event)" />
              </template>
              <template v-else>
                <input v-model="subValue[s.id]" :placeholder="t(`flow.ph_${s.kind}`)" style="flex: 1 1 200px" />
                <button type="button" class="primary" :disabled="busy || !(subValue[s.id] ?? '').trim()" @click="submitSpecValue(s)">{{ t('flow.submit') }}</button>
              </template>
            </div>
          </article>
        </section>

        <!-- Shared & uploaded files -->
        <section class="card stack">
          <div class="row" style="justify-content: space-between; align-items: center">
            <h2>{{ t('share.sharedFiles') }}</h2>
            <span v-if="data.share.scope === 'deliver'" class="muted small">
              {{ t('share.filesUsed', { n: data.share.uploaded_files ?? 0, max: data.share.max_files ?? 20 }) }}
            </span>
          </div>
          <p v-if="!data.item.attachments.length" class="muted small">{{ t('share.noFiles') }}</p>
          <ul v-else class="file-list">
            <li v-for="a in data.item.attachments" :key="a.id" class="row" style="justify-content: space-between">
              <a :href="publicAttachmentUrl(code, a.id)">{{ a.file_name }}</a>
              <span class="muted small">
                {{ formatBytes(a.size_bytes) }}
                <template v-if="a.from_external && a.external_actor"> · {{ a.external_actor }}</template>
              </span>
            </li>
          </ul>
          <div v-if="data.item.is_open && data.share.scope === 'deliver'" class="stack box">
            <label class="field">{{ t('share.uploadFiles') }}
              <input ref="fileInput" type="file" multiple @change="pickFiles" />
            </label>
            <div class="row">
              <button type="button" class="primary" :disabled="busy || !uploadFiles.length" @click="uploadGeneral">{{ t('share.uploadBtn') }}</button>
            </div>
          </div>
        </section>

        <!-- External delivery note / comment -->
        <section v-if="data.item.is_open && data.share.scope === 'deliver'" class="card stack">
          <h2>{{ t('share.leaveNote') }}</h2>
          <textarea v-model="noteText" rows="3" maxlength="4000" :placeholder="t('share.notePh')" />
          <div>
            <button type="button" class="primary" :disabled="busy || !noteText.trim()" @click="sendNote">{{ t('share.sendNote') }}</button>
          </div>
        </section>

        <!-- External customer acceptance -->
        <section v-if="data.item.is_open && data.share.scope === 'accept'" class="card stack">
          <h2>{{ t('share.scope_accept') }}</h2>
          <textarea v-model="acceptNote" rows="3" maxlength="4000" :placeholder="t('share.acceptNotePh')" />
          <div class="row">
            <button type="button" class="primary" :disabled="busy" @click="sendAccept('approved')">{{ t('share.acceptApprove') }}</button>
            <button type="button" :disabled="busy || !acceptNote.trim()" @click="sendAccept('changes_requested')">{{ t('share.acceptChanges') }}</button>
          </div>
        </section>

        <!-- External activity log -->
        <section class="card stack">
          <h2>{{ t('share.extActivity') }}</h2>
          <p v-if="!data.item.events.length" class="muted small">{{ t('share.noActivity') }}</p>
          <ol v-else class="history">
            <li v-for="e in data.item.events" :key="e.id" class="small">
              <strong>{{ e.external_actor || t('share.externalBadge') }}</strong>
              {{ evLabel(e) }}
              <span class="muted"> · {{ fmt.format(new Date(e.created_at)) }}</span>
            </li>
          </ol>
        </section>
      </template>
    </main>
  </div>
</template>

<style scoped>
.ext-shell { min-height: 100vh; }
.ext-bar { display: flex; flex-wrap: wrap; justify-content: space-between; align-items: center; gap: 12px; padding: 12px 24px; background: var(--surface); border-bottom: 1px solid var(--line); }
.ext-main { max-width: 860px; margin: 0 auto; padding: 20px 16px 48px; }
.narrow { max-width: 440px; margin: 24px auto; }
h1 { margin: 0; font-size: 22px; }
h2 { margin: 0; font-size: 16px; }
.small { font-size: 12px; }
.desc { margin: 0; white-space: pre-wrap; overflow-wrap: anywhere; }
.note-box { padding: 10px 12px; border-radius: 8px; background: var(--inset); border-left: 3px solid var(--accent); }
.box { background: var(--inset); border-radius: 10px; padding: 12px; }
.bar { height: 8px; border-radius: 99px; background: var(--inset); overflow: hidden; }
.bar-fill { height: 100%; background: var(--accent); transition: width 0.2s; }
.phaseRow td { background: var(--inset); }
.spec { border: 1px solid var(--line); border-radius: 10px; padding: 10px 12px; display: flex; flex-direction: column; gap: 6px; }
.spec.met { border-color: var(--accent); background: var(--accent-soft); }
.file-list { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 8px; }
textarea { padding: 8px 12px; border: 1px solid var(--line-strong); border-radius: 8px; background: var(--surface); color: var(--text); font: inherit; resize: vertical; }
.history { margin: 0; padding-left: 18px; display: flex; flex-direction: column; gap: 6px; }
input[type="file"] { padding: 6px 0; height: auto; border: 0; }
</style>
