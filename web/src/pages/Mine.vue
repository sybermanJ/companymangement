<script setup lang="ts">
import { computed, onMounted, reactive, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRoute } from 'vue-router'
import Shell from './Shell.vue'
import ItemPanel from './ItemPanel.vue'
import { api, type Handoff, type Item, type Member, type Project, type Timer } from '../lib/api'
import { errorText } from '../lib/errors'
import { hours } from '../lib/dates'
import { me } from '../lib/session'

type GroupKey = 'project' | 'request' | 'routine'
type TabKey = 'all' | GroupKey

const ROUTINE_PREVIEW = 5
const STATUS_RANK: Record<string, number> = { in_progress: 0, in_review: 1, blocked: 2, todo: 3 }
const STATUS_OPTIONS = ['in_progress', 'in_review', 'blocked', 'todo'] as const

const { t } = useI18n()
const route = useRoute()
const items = ref<Item[]>([])
const claimable = ref<Item[]>([])
const sent = ref<Handoff[]>([])
const timer = ref<Timer | null>(null)
const members = ref<Member[]>([])
const projects = ref<Project[]>([])
const open = ref<string | null>(typeof route.query.item === 'string' ? route.query.item : null)
const error = ref('')
const notice = ref('')
const showReq = ref(false)
const tab = ref<TabKey>('all')
const q = ref('')
const statusFilter = ref('')
const showAllRoutines = ref(false)
const collapsed = reactive<Record<GroupKey, boolean>>({ project: false, request: false, routine: false })
const req = reactive({ to_user: '', title: '', description: '', due: '', project_id: '' })

watch(() => route.query.item, (v) => { if (typeof v === 'string') open.value = v })

async function load() {
  const d = await api.get<{ items: Item[]; timer: Timer | null; claimable: Item[]; sent_handoffs: Handoff[] }>('/my/items')
  items.value = d.items
  timer.value = d.timer
  claimable.value = d.claimable
  sent.value = d.sent_handoffs
}
async function onPanelChanged() {
  await load()
  if (open.value && !items.value.some((i) => i.id === open.value)) {
    open.value = null
  }
}
onMounted(async () => {
  try {
    await load()
    ;[members.value, projects.value] = await Promise.all([api.get<Member[]>('/members'), api.get<Project[]>('/projects')])
  } catch (e) {
    error.value = errorText(e, t)
  }
})

const projectMap = computed(() => new Map(projects.value.map((p) => [p.id, p])))
const running = computed(() => items.value.find((i) => i.id === timer.value?.work_item_id))
const today = computed(() => {
  const d = new Date()
  const y = d.getFullYear()
  const m = String(d.getMonth() + 1).padStart(2, '0')
  const day = String(d.getDate()).padStart(2, '0')
  return `${y}-${m}-${day}`
})

function kindOf(i: Item): GroupKey {
  if (i.kind === 'routine') return 'routine'
  if (i.kind === 'request') return 'request'
  return 'project'
}

function compareGroup(k: GroupKey) {
  return (a: Item, b: Item): number => {
    const ra = STATUS_RANK[a.status] ?? 9
    const rb = STATUS_RANK[b.status] ?? 9
    if (ra !== rb) return ra - rb
    if (k === 'routine') {
      const da = a.occurrence_date ?? a.planned_end ?? ''
      const db = b.occurrence_date ?? b.planned_end ?? ''
      if (da !== db) return db.localeCompare(da)
      return (b.key ?? '').localeCompare(a.key ?? '', undefined, { numeric: true })
    }
    const da = a.planned_end ?? '9999-12-31'
    const db = b.planned_end ?? '9999-12-31'
    if (da !== db) return da.localeCompare(db)
    return (a.key ?? '').localeCompare(b.key ?? '', undefined, { numeric: true })
  }
}

const counts = computed(() => {
  const c = { all: items.value.length, project: 0, request: 0, routine: 0 }
  for (const i of items.value) c[kindOf(i)] += 1
  return c
})

const filtered = computed(() => {
  const needle = q.value.trim().toLowerCase()
  return items.value.filter((i) => {
    if (statusFilter.value && i.status !== statusFilter.value) return false
    if (!needle) return true
    const proj = i.project_id ? projectMap.value.get(i.project_id) : undefined
    const hay = `${i.key ?? ''} ${i.title} ${proj?.key ?? ''} ${proj?.name ?? ''}`.toLowerCase()
    return hay.includes(needle)
  })
})

const groups = computed(() => {
  const order: GroupKey[] = tab.value === 'all' ? ['project', 'request', 'routine'] : [tab.value]
  return order
    .map((k) => {
      const list = filtered.value.filter((i) => kindOf(i) === k).sort(compareGroup(k))
      const fold = tab.value === 'all' && k === 'routine' && !showAllRoutines.value && !q.value.trim() && list.length > ROUTINE_PREVIEW
      return {
        k,
        total: list.length,
        shown: fold ? list.slice(0, ROUTINE_PREVIEW) : list,
        hiddenCount: fold ? list.length - ROUTINE_PREVIEW : 0,
      }
    })
    .filter((g) => g.total > 0)
})

const visibleCount = computed(() => groups.value.reduce((acc, g) => acc + g.total, 0))

function statusTone(status: string): string {
  if (status === 'in_progress') return 'tone-progress'
  if (status === 'in_review') return 'tone-review'
  if (status === 'blocked') return 'tone-blocked'
  return ''
}

function isOverdue(i: Item): boolean {
  return Boolean(i.planned_end && i.planned_end < today.value && i.status !== 'done' && i.status !== 'cancelled')
}

async function run(fn: () => Promise<unknown>, ok?: string) {
  error.value = ''
  notice.value = ''
  try {
    await fn()
    if (ok) notice.value = ok
    await load()
  } catch (e) {
    error.value = errorText(e, t)
  }
}
const claim = (i: Item) => run(async () => { await api.post(`/items/${i.id}/claim`); open.value = i.id }, t('flow.claimed'))
const cancel = (h: Handoff) => run(() => api.post(`/handoffs/${h.id}/decide`, { action: 'cancel' }))
const sendRequest = () => run(async () => {
  await api.post('/requests', { to_user: req.to_user, title: req.title, description: req.description, due: req.due || null, project_id: req.project_id || null })
  Object.assign(req, { to_user: '', title: '', description: '', due: '', project_id: '' })
  showReq.value = false
}, t('flow.requestSent'))
</script>

<template>
  <Shell>
    <div class="stack">
      <div class="row" style="justify-content: space-between">
        <h1>{{ t('work.mine') }}</h1>
        <button class="primary" type="button" @click="showReq = !showReq">+ {{ t('flow.newRequest') }}</button>
      </div>
      <p v-if="error" class="notice error" role="alert">{{ error }}</p>
      <p v-if="notice" class="notice ok" role="status">{{ notice }}</p>
      <p v-if="running" class="notice ok">{{ t('work.timerRunning', { key: running.key, title: running.title }) }}</p>

      <form v-if="showReq" class="card stack" @submit.prevent="sendRequest">
        <h2>{{ t('flow.newRequest') }}</h2>
        <p class="muted small">{{ t('flow.requestHint') }}</p>
        <div class="row">
          <label class="field" style="flex: 1 1 200px">{{ t('flow.to') }}
            <select v-model="req.to_user" required><option value="">{{ t('org.choose') }}</option><option v-for="m in members.filter((x) => x.status === 'active' && x.user_id !== me?.user_id)" :key="m.user_id" :value="m.user_id">{{ m.display_name }}</option></select>
          </label>
          <label class="field" style="flex: 2 1 260px">{{ t('work.title') }}<input v-model="req.title" required maxlength="300" /></label>
          <label class="field">{{ t('flow.due') }}<input v-model="req.due" type="date" /></label>
          <label class="field">{{ t('flow.project') }}
            <select v-model="req.project_id"><option value="">{{ t('common.none') }}</option><option v-for="p in projects" :key="p.id" :value="p.id">{{ p.key }} {{ p.name }}</option></select>
          </label>
        </div>
        <label class="field">{{ t('work.description') }}<textarea v-model="req.description" rows="3" maxlength="20000" /></label>
        <div class="row"><button class="primary" type="submit">{{ t('flow.send') }}</button><button type="button" @click="showReq = false">{{ t('common.cancel') }}</button></div>
      </form>

      <div class="stack" style="min-width: 0">
        <section v-if="claimable.length" class="stack">
          <h2>{{ t('flow.claimable') }} <span class="cnt">{{ claimable.length }}</span></h2>
          <ul class="list">
            <li v-for="i in claimable" :key="i.id" class="card itemrow static">
              <span class="muted small">{{ i.key }}</span>
              <span class="ttl">{{ i.title }}</span>
              <button type="button" class="primary" @click="claim(i)">{{ t('flow.claim') }}</button>
            </li>
          </ul>
        </section>

        <template v-if="items.length">
          <div role="tablist" class="tabs" :aria-label="t('work.mine')">
            <button role="tab" type="button" :aria-selected="tab === 'all'" :class="{ on: tab === 'all' }" @click="tab = 'all'; showReq = false">
              {{ t('ui.mineAll') }} <span class="tab-cnt">{{ counts.all }}</span>
            </button>
            <button role="tab" type="button" :aria-selected="tab === 'project'" :class="{ on: tab === 'project' }" @click="tab = 'project'; showReq = false">
              {{ t('flow.group_project') }} <span class="tab-cnt">{{ counts.project }}</span>
            </button>
            <button role="tab" type="button" :aria-selected="tab === 'request'" :class="{ on: tab === 'request' }" @click="tab = 'request'; showReq = false">
              {{ t('flow.group_request') }} <span class="tab-cnt">{{ counts.request }}</span>
            </button>
            <button role="tab" type="button" :aria-selected="tab === 'routine'" :class="{ on: tab === 'routine' }" @click="tab = 'routine'; showReq = false">
              {{ t('flow.group_routine') }} <span class="tab-cnt">{{ counts.routine }}</span>
            </button>
          </div>

          <div class="row filter-bar">
            <input v-model="q" type="search" :placeholder="t('ui.mineSearch')" :aria-label="t('ui.mineSearch')" style="flex: 1 1 220px" />
            <select v-model="statusFilter" :aria-label="t('work.status')">
              <option value="">{{ t('ui.mineAllStatuses') }}</option>
              <option v-for="s in STATUS_OPTIONS" :key="s" :value="s">{{ t(`work.s_${s}`) }}</option>
            </select>
            <span class="muted small">{{ t('lc.count', { n: visibleCount }) }}</span>
          </div>
        </template>

        <p v-if="!items.length && !claimable.length && !error" class="muted">{{ t('work.noMine') }}</p>
        <p v-else-if="items.length && !groups.length" class="muted">{{ t('ui.mineNoMatch') }}</p>

        <section v-for="g in groups" :key="g.k" class="stack group-sec">
          <button v-if="tab === 'all'" type="button" class="group-head" :aria-expanded="!collapsed[g.k]" @click="collapsed[g.k] = !collapsed[g.k]">
            <span class="chev" :class="{ closed: collapsed[g.k] }">▾</span>
            <h2>{{ t(`flow.group_${g.k}`) }}</h2>
            <span class="cnt">{{ g.total }}</span>
          </button>
          <template v-if="tab !== 'all' || !collapsed[g.k]">
            <ul class="list">
              <li v-for="i in g.shown" :key="i.id">
                <button type="button" class="card itemrow" :class="{ on: open === i.id }" @click="open = i.id">
                  <span class="muted small key-col">{{ i.key }}</span>
                  <span class="ttl">{{ i.title }}</span>
                  <span v-if="i.open_handoff" class="pill level-warn">{{ t(`flow.state_${i.open_handoff}`) }}</span>
                  <span class="badge" :class="statusTone(i.status)">{{ t(`work.s_${i.status}`) }}</span>
                  <span v-if="i.planned_end" class="muted small date-col" :class="{ overdue: isOverdue(i) }">{{ i.planned_end }}</span>
                  <span class="muted small">{{ hours(i.logged_minutes) }}{{ t('work.hours') }}</span>
                </button>
              </li>
            </ul>
            <div v-if="g.hiddenCount > 0" class="more-row">
              <button type="button" class="more-btn" @click="showAllRoutines = true">{{ t('ui.mineShowMore', { n: g.hiddenCount }) }}</button>
            </div>
            <div v-else-if="tab === 'all' && g.k === 'routine' && showAllRoutines && g.total > ROUTINE_PREVIEW" class="more-row">
              <button type="button" class="more-btn" @click="showAllRoutines = false">{{ t('ui.mineShowLess') }}</button>
            </div>
          </template>
        </section>

        <section v-if="sent.length" class="stack">
          <h2>{{ t('flow.sent') }} <span class="cnt">{{ sent.length }}</span></h2>
          <ul class="list">
            <li v-for="h in sent" :key="h.id" class="card itemrow static">
              <span class="muted small">{{ h.item_key }}</span>
              <span class="ttl">{{ h.item_title }} → {{ h.to_name }}</span>
              <span class="pill level-warn">{{ t(`flow.state_${h.state}`) }}</span>
              <button type="button" @click="cancel(h)">{{ t('flow.cancelHandoff') }}</button>
            </li>
          </ul>
        </section>
        <ItemPanel v-if="open" :item-id="open" :members="members" @close="open = null" @changed="onPanelChanged" />
      </div>
    </div>
  </Shell>
</template>

<style scoped>
h2 { font-size: 16px; margin: 0; }
.tabs { display: flex; gap: 4px; border-bottom: 1px solid var(--line); flex-wrap: wrap; }
.tabs button { border: 0; border-bottom: 2px solid transparent; border-radius: 6px 6px 0 0; background: transparent; padding: 8px 14px; font-weight: 500; color: var(--text-2); display: inline-flex; align-items: center; gap: 6px; }
.tabs button.on { border-bottom-color: var(--accent); color: var(--accent); font-weight: 600; }
.tab-cnt { font-size: 12px; padding: 1px 6px; border-radius: 999px; background: var(--inset); color: var(--text-2); font-weight: 500; }
.tabs button.on .tab-cnt { background: var(--accent-soft); color: var(--accent); }
.filter-bar { align-items: center; gap: 8px; }
.group-sec { gap: 8px; }
.group-head { display: inline-flex; align-items: center; gap: 6px; align-self: flex-start; border: 0; background: transparent; padding: 2px 4px; height: auto; color: var(--text); cursor: pointer; }
.group-head:hover { color: var(--accent); }
.chev { font-size: 12px; color: var(--text-2); transition: transform .12s; }
.chev.closed { transform: rotate(-90deg); }
.cnt { font-size: 12px; padding: 1px 7px; border-radius: 999px; background: var(--inset); color: var(--text-2); font-weight: 500; }
.list { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 8px; min-width: 0; }
.itemrow { width: 100%; height: auto; display: flex; flex-wrap: wrap; align-items: center; gap: 10px; text-align: left; padding: 12px 16px; }
.itemrow.on { border-color: var(--accent); }
.key-col { min-width: 56px; }
.ttl { flex: 1 1 200px; min-width: 0; overflow-wrap: anywhere; }
.date-col { font-variant-numeric: tabular-nums; }
.date-col.overdue { color: var(--danger); font-weight: 500; }
.badge.tone-progress { background: var(--accent-soft); color: var(--accent); border-color: var(--accent); }
.badge.tone-review { background: var(--warn-bg); color: var(--warn); }
.badge.tone-blocked { background: var(--danger-bg, #fee2e2); color: var(--danger); }
.more-row { display: flex; justify-content: flex-start; }
.more-btn { font-size: 13px; padding: 6px 12px; height: auto; }
textarea { padding: 8px 12px; border: 1px solid var(--line-strong); border-radius: 8px; background: var(--surface); color: var(--text); font: inherit; resize: vertical; }
</style>
