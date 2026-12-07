<script setup lang="ts">
// Centered focus modal for one work item: dimmed backdrop, left main workspace
// (Time & Logs / Deliverables & Git / External Shares) + right attribute & flow sidebar.
import { computed, onMounted, onUnmounted, reactive, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { api, uploadFiles, ApiError, type Attachment, type Commit, type Handoff, type Item, type ItemDetail, type ItemEvent, type Member, type Spec, type Submission, type Timer, type WorkLog } from '../lib/api'
import { setAttachmentExternal } from '../lib/shares'
import ShareManager from './ShareManager.vue'
import { me } from '../lib/session'
import { errorText } from '../lib/errors'
import { hours } from '../lib/dates'

const props = defineProps<{ itemId: string; members: Member[] }>()
const emit = defineEmits<{ close: []; changed: [] }>()
const { t, locale } = useI18n()

type MainTab = 'work' | 'deliver' | 'share'
const tab = ref<MainTab>('work')
const showHandoffForm = ref(false)

const item = ref<Item | null>(null)
const logs = ref<WorkLog[]>([])
const attachments = ref<Attachment[]>([])
const events = ref<ItemEvent[]>([])
const canManage = ref(false)
const specs = ref<Spec[]>([])
const submissions = ref<Submission[]>([])
const handoffs = ref<Handoff[]>([])
const commits = ref<Commit[]>([])
const canReassign = ref(false)
const canReturn = ref(false)
const timer = ref<Timer | null>(null)
const error = ref('')
const notice = ref('')
const STATUSES = ['todo', 'in_progress', 'blocked', 'in_review', 'done', 'cancelled']

const isHolder = computed(() => item.value?.holder_user_id === me.value?.user_id)
const canEditStatus = computed(() => canManage.value || isHolder.value)
const fmt = computed(() => new Intl.DateTimeFormat(locale.value, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' }))

function onKey(e: KeyboardEvent) {
  if (e.key === 'Escape') emit('close')
}
onMounted(() => {
  window.addEventListener('keydown', onKey)
  document.body.style.overflow = 'hidden'
  load().catch((e) => (error.value = errorText(e, t)))
})
onUnmounted(() => {
  window.removeEventListener('keydown', onKey)
  document.body.style.overflow = ''
})

async function load() {
  const d = await api.get<ItemDetail>(`/items/${props.itemId}`)
  item.value = d.item
  specs.value = d.specs
  submissions.value = d.submissions
  handoffs.value = d.handoffs
  commits.value = d.commits
  canReassign.value = d.can_reassign
  canReturn.value = d.can_return
  logs.value = d.logs
  attachments.value = d.attachments
  events.value = d.events.slice().reverse()
  canManage.value = d.can_manage
  timer.value = (await api.get<{ timer: Timer | null }>('/my/items')).timer
}
watch(() => props.itemId, () => {
  error.value = ''
  notice.value = ''
  tab.value = 'work'
  showHandoffForm.value = false
  load().catch((e) => (error.value = errorText(e, t)))
})

async function act(fn: () => Promise<unknown>, ok?: string) {
  error.value = ''
  notice.value = ''
  try {
    await fn()
    if (ok) notice.value = ok
    emit('changed')
  } catch (e) {
    error.value = e instanceof ApiError && e.status === 409 ? t('work.conflict') : errorText(e, t)
  }
  await load().catch(() => undefined)
}

const missing = computed(() => specs.value.filter((s) => s.required && s.submitted < s.min_count))
const isOpen = computed(() => !!item.value && !['done', 'cancelled'].includes(item.value.status))
const statusKey = ref(0)
async function setStatus(status: string) {
  error.value = ''
  notice.value = ''
  try {
    await api.post(`/items/${props.itemId}/status`, { version: item.value!.version, status })
    emit('changed')
  } catch (e) {
    statusKey.value += 1
    if (e instanceof ApiError && e.code === 'deliverables_missing') {
      tab.value = 'deliver'
    }
    error.value = e instanceof ApiError && e.status === 409 ? t('work.conflict') : errorText(e, t)
  }
  await load().catch(() => undefined)
}
const overrideReason = ref('')
const forceDone = () => act(() => api.post(`/items/${props.itemId}/status`, { version: item.value!.version, status: 'done', override_deliverables: true, note: overrideReason.value }), t('work.saved'))

// Deliverables
const subValue = reactive<Record<string, string>>({})
const submitValue = (s: Spec) => act(async () => {
  await api.post(`/items/${props.itemId}/submissions`, { spec_id: s.id, value: subValue[s.id] ?? '' })
  subValue[s.id] = ''
}, t('work.saved'))
const submitFile = (s: Spec, e: Event) => {
  const input = e.target as HTMLInputElement
  const fs = [...(input.files ?? [])]
  if (!fs.length) return
  return act(async () => {
    await uploadFiles(props.itemId, fs, undefined, s.id)
    input.value = ''
  }, t('work.saved'))
}
const MEDIA = ['image', 'audio', 'video', 'file']
const ACCEPT: Record<string, string> = { image: 'image/*', audio: 'audio/*', video: 'video/*', file: '*/*' }
const subsFor = (id: string) => submissions.value.filter((x) => x.spec_id === id)
const attName = (id: string | null) => attachments.value.find((a) => a.id === id)?.file_name ?? ''
const newSpec = reactive({ kind: 'text', instructions: '', min_count: 1 })
const addSpec = () => act(async () => {
  await api.post(`/items/${props.itemId}/deliverables`, { ...newSpec })
  newSpec.instructions = ''
}, t('work.saved'))

// Hand-off
const ho = reactive({ to_user: '', reason: '', new_due: '' })
const others = computed(() => props.members.filter((m) => m.status === 'active' && m.user_id !== item.value?.holder_user_id))
const handOff = () => act(async () => {
  await api.post(`/items/${props.itemId}/handoffs`, { version: item.value!.version, to_user: ho.to_user, reason: ho.reason, new_due: ho.new_due || null })
  Object.assign(ho, { to_user: '', reason: '', new_due: '' })
  showHandoffForm.value = false
}, t('flow.handoffSent'))
const openHandoff = computed(() => handoffs.value.find((h) => h.state === 'pending_approval' || h.state === 'pending_accept'))
const decide = (h: Handoff, action: string, note = '') => act(() => api.post(`/handoffs/${h.id}/decide`, { action, note }))
const declineNote = ref('')
const returnBack = () => act(() => api.post(`/items/${props.itemId}/return`, { reason: '' }))

// Commits
const cm = reactive({ sha: '', url: '', message: '' })
const linkCommit = () => act(async () => {
  await api.post(`/items/${props.itemId}/commits`, { ...cm })
  Object.assign(cm, { sha: '', url: '', message: '' })
}, t('work.saved'))
const patch = (body: Record<string, unknown>) => act(() => api.patch(`/items/${props.itemId}`, { version: item.value!.version, ...body }), t('work.saved'))

const log = reactive({ minutes: 60, custom: '', description: '' })
const files = ref<File[]>([])
const fileInput = ref<HTMLInputElement | null>(null)
function pickFiles(e: Event) {
  files.value = [...((e.target as HTMLInputElement).files ?? [])]
}
const saveLog = () => act(async () => {
  const minutes = log.custom ? Math.round(Number(log.custom) * 60) : log.minutes
  const row = await api.post<WorkLog>(`/items/${props.itemId}/logs`, { minutes, description: log.description })
  if (files.value.length) await uploadFiles(props.itemId, files.value, row.id)
  log.description = ''
  log.custom = ''
  files.value = []
  if (fileInput.value) fileInput.value.value = ''
}, t('work.saved'))
const deleteLog = (id: string) => act(() => api.del(`/logs/${id}`))
const startTimer = () => act(() => api.post('/timer/start', { work_item_id: props.itemId }))
const stopTimer = () => act(() => api.post('/timer/stop', { description: log.description }))

const attFor = (logId: string) => attachments.value.filter((a) => a.work_log_id === logId)
const loose = computed(() => attachments.value.filter((a) => !a.work_log_id))
const url = (a: Attachment) => `/api/v1/attachments/${a.id}`
const toggleExternal = (a: Attachment, visible: boolean) => act(() => setAttachmentExternal(a.id, visible), t('work.saved'))

function evActor(e: ItemEvent): string {
  if (e.share_link_id) {
    const ext = e.external_actor || t('share.externalBadge')
    return `${ext}（${t('share.externalBadge')} · ${e.actor_name}）`
  }
  return e.kind === 'commit_linked' && e.payload?.author ? String(e.payload.author) : e.actor_name
}

function evText(e: ItemEvent): string {
  const p = e.payload as Record<string, unknown>
  const st = (s: unknown) => t(`work.s_${String(s)}`)
  switch (e.kind) {
    case 'status_changed': return t('work.ev_status_changed', { from: st(p.from), to: st(p.to) })
    case 'logged': case 'log_deleted': return t(`work.ev_${e.kind}`, { h: hours(Number(p.minutes)) })
    case 'attachment_added': return t('work.ev_attachment_added', { name: String(p.name) })
    case 'external_attachment_added': return t('share.ev_external_attachment_added', { name: String(p.name ?? '') })
    case 'external_deliverable_submitted': return t('share.ev_external_deliverable_submitted', { kind: t(`flow.k_${String(p.kind ?? 'file')}`) })
    case 'external_comment': return t('share.ev_external_comment', { note: String(p.note ?? '') })
    case 'external_acceptance': {
      const base = p.decision === 'approved' ? t('share.ev_external_acceptance_approved') : t('share.ev_external_acceptance_changes')
      return p.note ? `${base}：${String(p.note)}` : base
    }
    case 'handoff_requested': return t('flow.ev_handoff_requested', { to: String(p.to_name ?? ''), reason: String(p.reason ?? '') })
    case 'reassigned': return t('flow.ev_reassigned', { from: String(p.from_name ?? ''), to: String(p.to_name ?? '') })
    case 'commit_linked': return t('flow.ev_commit_linked', { sha: String(p.sha ?? '') })
    case 'deliverable_submitted': return t('flow.ev_deliverable_submitted', { kind: t(`flow.k_${String(p.kind)}`) })
    case 'handoff_approved': case 'handoff_rejected': case 'handoff_declined': case 'handoff_cancelled': case 'claimed':
      return t(`flow.ev_${e.kind}`) + (p.note ? `：${String(p.note)}` : '')
    default: return t(`work.ev_${e.kind}`)
  }
}
</script>

<template>
  <Teleport to="body">
    <div class="modal-backdrop" role="presentation" @click.self="emit('close')">
      <section class="modal-card" role="dialog" aria-modal="true" :aria-label="item?.title ?? ''">
        <!-- Top bar -->
        <header class="modal-head">
          <div style="min-width: 0">
            <div class="row meta-row">
              <span class="badge">{{ item?.key }}</span>
              <span v-if="item" class="badge accent">{{ t(`work.s_${item.status}`) }}</span>
              <span v-if="item && (item.kind === 'routine' || item.kind === 'request')" class="muted small">
                {{ t(`flow.kind_${item.kind}`) }}<template v-if="item.occurrence_date"> · {{ item.occurrence_date }}</template>
              </span>
              <span v-if="item?.handoff_count" class="muted small">· {{ t('flow.handoffCount', { n: item.handoff_count }) }}</span>
            </div>
            <h2 class="modal-title">{{ item?.title }}</h2>
          </div>
          <button type="button" class="close-btn" :aria-label="t('work.close')" @click="emit('close')">✕</button>
        </header>

        <!-- Banners -->
        <div v-if="openHandoff || notice || error" class="modal-banners stack">
          <div v-if="openHandoff" class="notice warn stack small" role="status">
            <span>{{ t(`flow.state_${openHandoff.state}`) }}：{{ openHandoff.from_name }} → {{ openHandoff.to_name }} · {{ openHandoff.reason }}</span>
            <div v-if="openHandoff.state === 'pending_accept' && openHandoff.to_user === me?.user_id" class="row">
              <button class="primary small-btn" type="button" @click="decide(openHandoff, 'accept')">{{ t('flow.accept') }}</button>
              <input v-model="declineNote" class="compact-input" :placeholder="t('flow.declineReason')" :aria-label="t('flow.declineReason')" />
              <button class="small-btn" type="button" :disabled="!declineNote.trim()" @click="decide(openHandoff, 'decline', declineNote)">{{ t('flow.decline') }}</button>
            </div>
            <div v-if="openHandoff.from_user === me?.user_id || openHandoff.requested_by === me?.user_id" class="row">
              <button class="small-btn" type="button" @click="decide(openHandoff, 'cancel')">{{ t('flow.cancelHandoff') }}</button>
            </div>
          </div>
          <p v-if="notice" class="notice ok small" role="status">{{ notice }}</p>
          <p v-if="error" class="notice error small" role="alert">{{ error }}</p>
        </div>

        <!-- Two-column focus body: Left main workspace + Right metadata & flow -->
        <div v-if="item" class="modal-cols">
          <div class="col-main">
            <div class="main-tabs-bar">
              <div role="tablist" class="ptabs">
                <button role="tab" type="button" :aria-selected="tab === 'work'" :class="{ on: tab === 'work' }" @click="tab = 'work'">
                  {{ t('ui.tabWork') }}<span v-if="logs.length" class="tcount">{{ logs.length }}</span>
                </button>
                <button role="tab" type="button" :aria-selected="tab === 'deliver'" :class="{ on: tab === 'deliver' }" @click="tab = 'deliver'">
                  {{ t('ui.tabDeliver') }}<span v-if="missing.length" class="tcount warn">{{ missing.length }}</span><span v-else-if="specs.length || commits.length" class="tcount">{{ specs.length + commits.length }}</span>
                </button>
                <button v-if="canEditStatus" role="tab" type="button" :aria-selected="tab === 'share'" :class="{ on: tab === 'share' }" @click="tab = 'share'">
                  {{ t('ui.tabShare') }}
                </button>
              </div>
              <button v-if="missing.length && isOpen && tab !== 'deliver'" type="button" class="missing-pill" @click="tab = 'deliver'">
                ⚠ {{ t('ui.missingDeliverablesHint', { n: missing.length }) }} →
              </button>
            </div>

            <div class="main-scroll stack">
              <!-- Tab 1: Work & Logs -->
              <template v-if="tab === 'work'">
                <p v-if="item.description" class="desc desc-box">{{ item.description }}</p>

                <section v-if="item.kind !== 'phase'" class="stack box">
                  <div class="row" style="justify-content: space-between; align-items: center">
                    <h3>{{ t('work.logWork') }}</h3>
                    <div class="row" style="gap: 6px">
                      <button v-if="!timer" type="button" class="small-btn" @click="startTimer">▶ {{ t('work.startTimer') }}</button>
                      <button v-else-if="timer.work_item_id === item.id" type="button" class="small-btn primary" @click="stopTimer">⏹ {{ t('work.stopTimer') }}</button>
                    </div>
                  </div>
                  <div role="group" :aria-label="t('work.minutes')" class="chips">
                    <button v-for="m in [30, 60, 120, 180, 240]" :key="m" type="button" :class="{ primary: !log.custom && log.minutes === m }" :aria-pressed="!log.custom && log.minutes === m" @click="log.minutes = m; log.custom = ''">{{ hours(m) }}{{ t('work.hours') }}</button>
                    <input v-model="log.custom" type="number" min="0.1" max="24" step="0.1" :aria-label="`${t('work.other')} (${t('work.hours')})`" :placeholder="t('work.other')" class="custom" />
                  </div>
                  <label class="field">{{ t('work.whatDone') }}<textarea v-model="log.description" rows="2" maxlength="20000" /></label>
                  <div class="row" style="justify-content: space-between; align-items: flex-end">
                    <label class="field" style="flex: 1 1 200px">{{ t('work.attach') }}
                      <input ref="fileInput" type="file" multiple accept="image/*,audio/*,video/*,*/*" capture="environment" @change="pickFiles" />
                    </label>
                    <button class="primary" type="button" @click="saveLog">{{ t('work.save') }}</button>
                  </div>
                </section>

                <section class="stack">
                  <h3>{{ t('work.logs') }}</h3>
                  <p v-if="!logs.length" class="muted small">{{ t('work.noLogs') }}</p>
                  <article v-for="l in logs" :key="l.id" class="log">
                    <div class="row" style="justify-content: space-between">
                      <strong>{{ l.user_name }} · {{ hours(l.minutes) }}{{ t('work.hours') }}</strong>
                      <span class="muted small">{{ fmt.format(new Date(l.started_at)) }}<template v-if="l.source === 'timer'"> · ⏱</template></span>
                    </div>
                    <p v-if="l.description" class="desc">{{ l.description }}</p>
                    <div v-if="attFor(l.id).length" class="atts">
                      <template v-for="a in attFor(l.id)" :key="a.id">
                        <a v-if="a.kind === 'image' && a.mime !== 'image/svg+xml'" :href="url(a)" target="_blank" rel="noopener"><img :src="url(a)" :alt="a.file_name" class="thumb" /></a>
                        <audio v-else-if="a.kind === 'audio'" :src="url(a)" controls preload="none" />
                        <video v-else-if="a.kind === 'video'" :src="url(a)" controls preload="metadata" class="thumb" />
                        <a v-else :href="url(a)" class="badge">{{ a.file_name }}</a>
                      </template>
                    </div>
                    <button v-if="l.user_id === me?.user_id && !l.locked" type="button" class="small-btn" @click="deleteLog(l.id)">{{ t('work.delete') }}</button>
                  </article>

                  <div v-if="loose.length" class="stack" style="gap: 6px">
                    <div v-for="a in loose" :key="a.id" class="row" style="justify-content: space-between; align-items: center">
                      <div class="row" style="gap: 6px; align-items: center">
                        <a :href="url(a)" class="badge">{{ a.file_name }}</a>
                        <span v-if="a.share_link_id" class="badge accent small">{{ t('share.externalBadge') }} · {{ a.external_actor }}</span>
                      </div>
                      <label v-if="canEditStatus && !a.share_link_id" class="small muted ext-toggle" :title="t('share.externalVisibleHint')">
                        <input type="checkbox" :checked="!!a.external_visible" @change="toggleExternal(a, ($event.target as HTMLInputElement).checked)" />
                        {{ t('share.externalVisible') }}
                      </label>
                    </div>
                  </div>
                </section>
              </template>

              <!-- Tab 2: Deliverables & Git -->
              <template v-else-if="tab === 'deliver'">
                <section class="stack">
                  <h3>{{ t('flow.deliverables') }}</h3>
                  <p v-if="!specs.length" class="muted small">{{ t('flow.noDeliverables') }}</p>
                  <article v-for="s in specs" :key="s.id" class="spec" :class="{ met: s.submitted >= s.min_count }">
                    <div class="row" style="justify-content: space-between">
                      <strong>{{ s.submitted >= s.min_count ? '✓' : '○' }} {{ t(`flow.k_${s.kind}`) }}<template v-if="s.min_count > 1"> ×{{ s.min_count }}</template></strong>
                      <span class="muted small">{{ s.submitted }}/{{ s.min_count }}<template v-if="!s.required"> · {{ t('flow.optional') }}</template></span>
                    </div>
                    <p v-if="s.instructions" class="muted small desc">{{ s.instructions }}</p>
                    <ul v-if="subsFor(s.id).length" class="subs">
                      <li v-for="x in subsFor(s.id)" :key="x.id" class="small"><template v-if="x.attachment_id"><a :href="`/api/v1/attachments/${x.attachment_id}`" target="_blank" rel="noopener">{{ attName(x.attachment_id) || t('flow.file') }}</a></template><template v-else-if="/^https?:\/\//.test(x.value)"><a :href="x.value" target="_blank" rel="noopener noreferrer">{{ x.value }}</a></template><template v-else>{{ x.value }}</template> · <template v-if="x.share_link_id"><span class="badge accent">{{ t('share.externalBadge') }}</span> {{ x.external_actor || t('share.externalBadge') }}（{{ x.submitted_by_name }}）</template><template v-else>{{ x.submitted_by_name }}</template></li>
                    </ul>
                    <div v-if="isOpen && (isHolder || canManage)" class="row">
                      <template v-if="MEDIA.includes(s.kind)">
                        <label class="field" style="flex: 1 1 200px">{{ t('flow.uploadFor') }}<input type="file" :accept="ACCEPT[s.kind]" @change="submitFile(s, $event)" /></label>
                      </template>
                      <template v-else>
                        <input v-model="subValue[s.id]" :placeholder="t(`flow.ph_${s.kind}`)" :aria-label="t(`flow.k_${s.kind}`)" style="flex: 1 1 200px" />
                        <button type="button" class="primary" :disabled="!(subValue[s.id] ?? '').trim()" @click="submitValue(s)">{{ t('flow.submit') }}</button>
                      </template>
                    </div>
                  </article>
                  <div v-if="missing.length && canManage && isOpen" class="row">
                    <input v-model="overrideReason" :placeholder="t('flow.overrideReason')" :aria-label="t('flow.overrideReason')" style="flex: 1 1 200px" />
                    <button type="button" :disabled="!overrideReason.trim()" @click="forceDone">{{ t('flow.forceDone') }}</button>
                  </div>
                  <form v-if="canManage && isOpen" class="row" @submit.prevent="addSpec">
                    <select v-model="newSpec.kind" :aria-label="t('flow.kind')"><option v-for="k in ['text', 'image', 'audio', 'video', 'file', 'git_commit', 'link', 'checklist']" :key="k" :value="k">{{ t(`flow.k_${k}`) }}</option></select>
                    <input v-model="newSpec.instructions" :placeholder="t('flow.instructions')" :aria-label="t('flow.instructions')" style="flex: 1 1 180px" />
                    <button type="submit">+ {{ t('flow.addDeliverable') }}</button>
                  </form>
                </section>

                <section v-if="item.kind !== 'phase'" class="stack">
                  <h3>{{ t('flow.commits') }}</h3>
                  <p v-if="!commits.length" class="muted small">{{ t('flow.noCommits') }}</p>
                  <ul class="subs">
                    <li v-for="c in commits" :key="c.id" class="small"><code>{{ c.sha.slice(0, 8) }}</code> <a v-if="c.url" :href="c.url" target="_blank" rel="noopener noreferrer">{{ c.message.split('\n')[0] || c.sha }}</a><template v-else>{{ c.message.split('\n')[0] }}</template> · {{ c.user_name ?? c.author_name }}<template v-if="c.repo_name"> · {{ c.repo_name }}</template></li>
                  </ul>
                  <form v-if="isHolder || canManage" class="row" @submit.prevent="linkCommit">
                    <input v-model="cm.sha" required pattern="[0-9a-fA-F]{7,64}" :placeholder="t('flow.sha')" :aria-label="t('flow.sha')" style="flex: 0 1 150px" />
                    <input v-model="cm.url" type="url" :placeholder="t('flow.commitUrl')" :aria-label="t('flow.commitUrl')" style="flex: 1 1 180px" />
                    <button type="submit">{{ t('flow.linkCommit') }}</button>
                  </form>
                </section>
              </template>

              <!-- Tab 3: External Collaboration -->
              <template v-else-if="tab === 'share' && canEditStatus">
                <ShareManager target-kind="work_item" :target-id="item.id" :can-create="canEditStatus" compact />
              </template>
            </div>
          </div>

          <!-- Right sidebar: attributes + hand-off + activity history -->
          <aside class="col-side stack">
            <div class="stack side-block">
              <label class="field">{{ t('work.status') }}
                <select :key="statusKey" :value="item.status" :disabled="!canEditStatus" @change="setStatus(($event.target as HTMLSelectElement).value)">
                  <option v-for="s in STATUSES" :key="s" :value="s">{{ t(`work.s_${s}`) }}</option>
                </select>
              </label>
              <label class="field">{{ t('work.holder') }}
                <select :value="item.holder_user_id ?? ''" :disabled="!canManage" @change="patch({ holder_user_id: ($event.target as HTMLSelectElement).value || null })">
                  <option value="">{{ t('work.unassigned') }}</option>
                  <option v-for="m in members.filter((x) => x.status === 'active')" :key="m.user_id" :value="m.user_id">{{ m.display_name }}</option>
                </select>
              </label>
              <div class="grid2">
                <label class="field">{{ t('work.start') }}<input type="date" :value="item.planned_start ?? ''" :disabled="!canManage" @change="patch({ planned_start: ($event.target as HTMLInputElement).value || null })" /></label>
                <label class="field">{{ t('work.end') }}<input type="date" :value="item.planned_end ?? ''" :disabled="!canManage" @change="patch({ planned_end: ($event.target as HTMLInputElement).value || null })" /></label>
              </div>
              <div v-if="item.kind === 'task'" class="stack" style="gap: 4px">
                <div class="row" style="justify-content: space-between">
                  <span class="small muted">{{ t('work.progress') }} · {{ item.progress_pct }}%</span>
                  <span class="small muted">{{ hours(item.logged_minutes) }} / {{ hours(item.estimate_minutes ?? 0) }} {{ t('work.hours') }}</span>
                </div>
                <input type="range" min="0" max="100" step="5" :value="item.progress_pct" :disabled="!canEditStatus" @change="patch({ progress_pct: Number(($event.target as HTMLInputElement).value) })" />
              </div>
            </div>

            <div v-if="isOpen && (canReassign || canReturn)" class="stack side-block">
              <div class="row" style="justify-content: space-between; align-items: center">
                <h3>{{ t('flow.handOff') }}</h3>
                <button v-if="canReassign && !openHandoff" type="button" class="small-btn" @click="showHandoffForm = !showHandoffForm">
                  {{ showHandoffForm ? t('common.cancel') : t('flow.handOff') }}
                </button>
              </div>
              <form v-if="showHandoffForm && canReassign && !openHandoff" class="stack" @submit.prevent="handOff">
                <label class="field">{{ t('flow.to') }}
                  <select v-model="ho.to_user" required><option value="">{{ t('org.choose') }}</option><option v-for="m in others" :key="m.user_id" :value="m.user_id">{{ m.display_name }}</option></select>
                </label>
                <label class="field">{{ t('flow.newDue') }}<input v-model="ho.new_due" type="date" /></label>
                <label class="field">{{ t('flow.reason') }}<input v-model="ho.reason" required maxlength="500" /></label>
                <p class="muted small desc">{{ t('flow.handoffHint') }}</p>
                <button class="primary small-btn" type="submit">{{ t('flow.send') }}</button>
              </form>
              <button v-if="canReturn && !openHandoff" type="button" class="small-btn" @click="returnBack">↩ {{ t('flow.returnBack') }}</button>
            </div>

            <div v-if="handoffs.length" class="stack side-block">
              <h3>{{ t('flow.chain') }}</h3>
              <ol class="history">
                <li v-for="h in handoffs" :key="h.id" class="small">
                  {{ h.from_name }} → {{ h.to_name }}
                  <span class="pill" :class="h.state === 'accepted' ? 'level-info' : h.state.startsWith('pending') ? 'level-warn' : 'level-critical'">{{ h.is_return ? t('flow.returned') : t(`flow.state_${h.state}`) }}</span>
                  <div class="muted">{{ h.reason }}<template v-if="h.decision_note"> · {{ h.decision_note }}</template> · {{ fmt.format(new Date(h.created_at)) }}</div>
                </li>
              </ol>
            </div>

            <div class="stack side-block">
              <h3>{{ t('work.history') }}</h3>
              <ol class="history">
                <li v-for="e in events" :key="e.id" class="small">
                  <strong>{{ evActor(e) }}</strong> {{ evText(e) }}
                  <div class="muted">{{ fmt.format(new Date(e.created_at)) }}</div>
                </li>
              </ol>
            </div>
          </aside>
        </div>
      </section>
    </div>
  </Teleport>
</template>

<style scoped>
.modal-backdrop {
  position: fixed;
  inset: 0;
  z-index: 100;
  background: rgba(15, 23, 42, 0.45);
  backdrop-filter: blur(2px);
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 20px;
}
.modal-card {
  width: min(1000px, 100%);
  height: min(86vh, 800px);
  background: var(--surface);
  border: 1px solid var(--line);
  border-radius: 14px;
  box-shadow: 0 24px 64px rgba(0, 0, 0, 0.24);
  display: flex;
  flex-direction: column;
  overflow: hidden;
}
.modal-head {
  flex: 0 0 auto;
  display: flex;
  justify-content: space-between;
  align-items: flex-start;
  gap: 12px;
  padding: 16px 22px 14px;
  border-bottom: 1px solid var(--line);
}
.meta-row { gap: 6px; align-items: center; margin-bottom: 4px; }
.modal-title { margin: 0; font-size: 20px; line-height: 1.3; overflow-wrap: anywhere; }
.close-btn { height: 32px; padding: 0 10px; flex-shrink: 0; }
.modal-banners { flex: 0 0 auto; padding: 10px 22px 0; gap: 6px; }
.modal-cols {
  flex: 1 1 auto;
  min-height: 0;
  display: grid;
  grid-template-columns: minmax(0, 1fr) 310px;
}
.col-main {
  min-width: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
  border-right: 1px solid var(--line);
}
.main-tabs-bar {
  flex: 0 0 auto;
  display: flex;
  flex-wrap: wrap;
  justify-content: space-between;
  align-items: center;
  gap: 8px;
  padding: 0 22px;
  border-bottom: 1px solid var(--line);
}
.main-scroll {
  flex: 1 1 auto;
  overflow-y: auto;
  padding: 16px 22px 22px;
}
.col-side {
  min-width: 0;
  min-height: 0;
  overflow-y: auto;
  background: var(--inset);
  padding: 16px 18px 22px;
}
.side-block {
  padding-bottom: 14px;
  border-bottom: 1px solid var(--line);
}
.side-block:last-child { border-bottom: 0; padding-bottom: 0; }
.side-block input[type="date"], .side-block select { height: 34px; padding: 0 8px; font-size: 13px; background: var(--surface); }
.grid2 { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 8px; }
.compact-input { height: 30px; padding: 0 8px; font-size: 12px; }
.missing-pill {
  height: 26px;
  padding: 0 10px;
  font-size: 12px;
  border-radius: 99px;
  border-color: var(--warn);
  background: color-mix(in srgb, var(--warn) 12%, var(--surface));
  color: var(--text);
}
.ptabs { display: flex; gap: 4px; }
.ptabs button {
  height: 40px;
  padding: 0 12px;
  border: 0;
  border-bottom: 2px solid transparent;
  border-radius: 0;
  background: transparent;
  color: var(--text-2);
  font-size: 13px;
  white-space: nowrap;
  display: inline-flex;
  align-items: center;
  gap: 5px;
}
.ptabs button.on { border-bottom-color: var(--accent); color: var(--accent); font-weight: 600; }
.tcount { font-size: 11px; padding: 0 5px; border-radius: 99px; background: var(--inset); color: var(--text-2); }
.tcount.warn { background: var(--danger); color: var(--surface); }
h3 { margin: 0; font-size: 14px; }
.box { background: var(--inset); border-radius: 10px; padding: 14px; }
.desc-box { padding: 10px 12px; border-radius: 8px; background: var(--inset); font-size: 13px; }
.chips { display: flex; flex-wrap: wrap; gap: 6px; }
.chips button { min-width: 52px; height: 32px; padding: 0 10px; font-size: 13px; }
.custom { width: 88px; height: 32px; }
textarea { padding: 8px 10px; border: 1px solid var(--line-strong); border-radius: 8px; background: var(--surface); color: var(--text); font: inherit; resize: vertical; }
.log { border-bottom: 1px solid var(--inset); padding-bottom: 10px; display: flex; flex-direction: column; gap: 6px; }
.desc { margin: 0; white-space: pre-wrap; overflow-wrap: anywhere; }
.atts { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; }
.thumb { max-width: 160px; max-height: 110px; border-radius: 6px; border: 1px solid var(--line); object-fit: cover; }
.small { font-size: 12px; }
.spec { border: 1px solid var(--line); border-radius: 10px; padding: 12px 14px; display: flex; flex-direction: column; gap: 8px; }
.spec.met { border-color: var(--accent); background: var(--accent-soft); }
.subs { margin: 0; padding-left: 18px; display: flex; flex-direction: column; gap: 4px; overflow-wrap: anywhere; }
code { font-family: ui-monospace, monospace; background: var(--inset); padding: 0 4px; border-radius: 4px; }
.small-btn { height: 28px; padding: 0 10px; align-self: flex-start; font-size: 12px; }
.history { margin: 0; padding-left: 16px; display: flex; flex-direction: column; gap: 8px; }
input[type="range"] { padding: 0; height: 24px; }
input[type="file"] { padding: 4px 0; height: auto; border: 0; }
.ext-toggle { display: inline-flex; align-items: center; gap: 4px; cursor: pointer; }
.ext-toggle input { height: auto; }
@media (max-width: 820px) {
  .modal-backdrop { padding: 0; }
  .modal-card { width: 100%; height: 100vh; border-radius: 0; }
  .modal-cols { grid-template-columns: minmax(0, 1fr); overflow-y: auto; }
  .col-main { border-right: 0; border-bottom: 1px solid var(--line); overflow: visible; }
  .main-scroll, .col-side { overflow: visible; }
}
</style>
