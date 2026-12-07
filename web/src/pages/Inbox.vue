<script setup lang="ts">
import { computed, onMounted, reactive, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import Shell from './Shell.vue'
import { api, type Handoff, type Notification } from '../lib/api'
import { errorText } from '../lib/errors'
import { unread } from '../lib/live'
import { money } from '../lib/money'
import type { Claim, Contract } from '../lib/lifecycle'

const PAGE_SIZE = 20

const { t, locale } = useI18n()
const router = useRouter()
const toApprove = ref<Handoff[]>([])
const toAccept = ref<Handoff[]>([])
const notes = ref<Notification[]>([])
const notesTotal = ref(0)
const page = ref(1)
const unreadOnly = ref(false)
const error = ref('')
const notice = ref('')
const reason = reactive<Record<string, string>>({})
const fmt = computed(() => new Intl.DateTimeFormat(locale.value, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' }))

const money_ = ref<{ claims: Claim[]; contracts: Contract[]; to_pay: Claim[]; to_confirm: Claim[] }>({ claims: [], contracts: [], to_pay: [], to_confirm: [] })
const moneyCount = computed(() => money_.value.claims.length + money_.value.contracts.length + money_.value.to_pay.length + money_.value.to_confirm.length)
const totalPages = computed(() => Math.max(1, Math.ceil(notesTotal.value / PAGE_SIZE)))

async function load() {
  money_.value = await api.get<typeof money_.value>('/approvals/waiting').catch(() => money_.value)
  const qs = new URLSearchParams({
    page: String(page.value),
    page_size: String(PAGE_SIZE),
    unread_only: String(unreadOnly.value),
  })
  const d = await api.get<{
    to_approve: Handoff[]
    to_accept: Handoff[]
    notifications: Notification[]
    notifications_total: number
    page: number
    unread: number
  }>(`/inbox?${qs.toString()}`)
  toApprove.value = d.to_approve
  toAccept.value = d.to_accept
  notes.value = d.notifications
  notesTotal.value = d.notifications_total ?? d.notifications.length
  page.value = d.page ?? page.value
  unread.value = d.unread
}
onMounted(() => load().catch((e) => (error.value = errorText(e, t))))

async function setFilter(onlyUnread: boolean) {
  unreadOnly.value = onlyUnread
  page.value = 1
  error.value = ''
  try {
    await load()
  } catch (e) {
    error.value = errorText(e, t)
  }
}

async function goPage(next: number) {
  if (next < 1 || next > totalPages.value || next === page.value) return
  page.value = next
  error.value = ''
  try {
    await load()
  } catch (e) {
    error.value = errorText(e, t)
  }
}

async function decide(h: Handoff, action: string) {
  error.value = ''
  notice.value = ''
  try {
    await api.post(`/handoffs/${h.id}/decide`, { action, note: reason[h.id] ?? '' })
    notice.value = t(`flow.done_${action}`)
    await load()
  } catch (e) {
    error.value = errorText(e, t)
  }
}
async function openNote(n: Notification) {
  if (!n.read_at) await api.post('/notifications/read', { id: n.id }).catch(() => undefined)
  if (n.link) router.push(n.link)
  else await load()
}
async function readAll() {
  await api.post('/notifications/read', {})
  await load()
}
const itemLink = (h: Handoff) => (h.project_id ? `/projects/${h.project_id}?item=${h.work_item_id}` : `/my?item=${h.work_item_id}`)
</script>

<template>
  <Shell>
    <div class="stack">
      <h1>{{ t('nav.inbox') }}</h1>
      <p v-if="error" class="notice error" role="alert">{{ error }}</p>
      <p v-if="notice" class="notice ok" role="status">{{ notice }}</p>

      <section class="stack">
        <h2>{{ t('lc.inboxTitle') }} <span class="muted">({{ moneyCount }})</span></h2>
        <p v-if="!moneyCount" class="empty">{{ t('flow.nothing') }}</p>
        <ul v-else class="notes">
          <li v-for="c in money_.claims" :key="c.id"><RouterLink class="note" :to="`/requests?id=${c.id}`"><span class="pill level-warn">{{ t('lc.toApprove') }}</span><span class="subject">{{ c.key }} {{ c.title }} <span class="muted small">— {{ c.applicant_name }} · {{ money(c.amount_minor, c.currency, locale) }}<template v-if="c.phase_title"> · {{ c.phase_title }}</template></span></span></RouterLink></li>
          <li v-for="c in money_.contracts" :key="c.id"><RouterLink class="note" :to="`/contracts?id=${c.id}`"><span class="pill level-warn">{{ t('lc.contractToApprove') }}</span><span class="subject">{{ c.key }} {{ c.title }} <span class="muted small">— {{ c.counterparty }} · {{ money(c.amount_minor, c.currency, locale) }}</span></span></RouterLink></li>
          <li v-for="c in money_.to_pay" :key="c.id"><RouterLink class="note" :to="`/requests?id=${c.id}&view=to_pay`"><span class="pill level-info">{{ t('lc.toPay') }}</span><span class="subject">{{ c.key }} {{ c.title }} <span class="muted small">— {{ c.applicant_name }} · {{ money(c.amount_minor, c.currency, locale) }}</span></span></RouterLink></li>
          <li v-for="c in money_.to_confirm" :key="c.id"><RouterLink class="note" :to="`/requests?id=${c.id}`"><span class="pill level-info">{{ t('lc.toConfirm') }}</span><span class="subject">{{ c.key }} {{ c.title }} <span class="muted small">— {{ c.applicant_name }} · {{ money(c.amount_minor, c.currency, locale) }}</span></span></RouterLink></li>
        </ul>
      </section>

      <section class="stack">
        <h2>{{ t('flow.toApprove') }} <span class="muted">({{ toApprove.length }})</span></h2>
        <p v-if="!toApprove.length" class="empty">{{ t('flow.nothing') }}</p>
        <article v-for="h in toApprove" :key="h.id" class="card stack">
          <div class="row" style="justify-content: space-between">
            <RouterLink :to="itemLink(h)"><strong>{{ h.item_key }} {{ h.item_title }}</strong></RouterLink>
            <span class="muted small">{{ fmt.format(new Date(h.created_at)) }}</span>
          </div>
          <div>{{ h.from_name }} → <strong>{{ h.to_name }}</strong> · {{ h.reason }}<template v-if="h.new_due"> · {{ t('flow.newDue') }} {{ h.new_due }}</template></div>
          <p class="muted small">{{ t('flow.crossDept') }}</p>
          <div class="row">
            <button class="primary" type="button" @click="decide(h, 'approve')">{{ t('flow.approve') }}</button>
            <input v-model="reason[h.id]" :placeholder="t('flow.rejectReason')" :aria-label="t('flow.rejectReason')" style="flex: 1 1 200px" />
            <button type="button" :disabled="!(reason[h.id] ?? '').trim()" @click="decide(h, 'reject')">{{ t('flow.reject') }}</button>
          </div>
        </article>
      </section>

      <section class="stack">
        <h2>{{ t('flow.toAccept') }} <span class="muted">({{ toAccept.length }})</span></h2>
        <p v-if="!toAccept.length" class="empty">{{ t('flow.nothing') }}</p>
        <article v-for="h in toAccept" :key="h.id" class="card stack">
          <div class="row" style="justify-content: space-between">
            <RouterLink :to="itemLink(h)"><strong>{{ h.item_key }} {{ h.item_title }}</strong></RouterLink>
            <span class="muted small">{{ fmt.format(new Date(h.created_at)) }}</span>
          </div>
          <div>{{ t('flow.from') }} {{ h.from_name }} · {{ h.reason }}<template v-if="h.note"> · {{ h.note }}</template><template v-if="h.new_due"> · {{ t('flow.newDue') }} {{ h.new_due }}</template></div>
          <div class="row">
            <button class="primary" type="button" @click="decide(h, 'accept')">{{ t('flow.accept') }}</button>
            <input v-model="reason[h.id]" :placeholder="t('flow.declineReason')" :aria-label="t('flow.declineReason')" style="flex: 1 1 200px" />
            <button type="button" :disabled="!(reason[h.id] ?? '').trim()" @click="decide(h, 'decline')">{{ t('flow.decline') }}</button>
          </div>
        </article>
      </section>

      <section class="stack">
        <div class="row note-head">
          <div class="row" style="align-items: center; gap: 10px">
            <h2>{{ t('flow.notifications') }} <span class="muted">({{ notesTotal }})</span></h2>
            <div class="seg" role="tablist" :aria-label="t('flow.notifications')">
              <button role="tab" type="button" :aria-selected="!unreadOnly" :class="{ on: !unreadOnly }" @click="setFilter(false)">{{ t('ui.mineAll') }}</button>
              <button role="tab" type="button" :aria-selected="unreadOnly" :class="{ on: unreadOnly }" @click="setFilter(true)">{{ t('ui.inboxUnread') }}<template v-if="unread"> ({{ unread }})</template></button>
            </div>
          </div>
          <button v-if="unread > 0" type="button" @click="readAll">{{ t('flow.readAll') }}</button>
        </div>
        <p v-if="!notes.length" class="empty">{{ unreadOnly ? t('ui.inboxNoUnread') : t('flow.nothing') }}</p>
        <ul v-else class="notes">
          <li v-for="n in notes" :key="n.id">
            <button type="button" class="note" :class="{ unread: !n.read_at }" @click="openNote(n)">
              <span class="pill" :class="n.kind === 'alert' ? 'level-critical' : n.kind.startsWith('handoff') || n.kind === 'approval_request' ? 'level-warn' : 'level-info'">{{ t(`flow.n_${n.kind}`) }}</span>
              <span class="subject">{{ n.subject }}<span v-if="n.body" class="muted small"> — {{ n.body }}</span></span>
              <span class="muted small">{{ fmt.format(new Date(n.created_at)) }}</span>
            </button>
          </li>
        </ul>
        <nav v-if="notesTotal > PAGE_SIZE" class="pager" :aria-label="t('flow.notifications')">
          <button type="button" :disabled="page <= 1" @click="goPage(page - 1)">{{ t('ui.pagePrev') }}</button>
          <span class="muted small">{{ t('ui.pageInfo', { page, pages: totalPages, total: notesTotal }) }}</span>
          <button type="button" :disabled="page >= totalPages" @click="goPage(page + 1)">{{ t('ui.pageNext') }}</button>
        </nav>
      </section>
    </div>
  </Shell>
</template>

<style scoped>
h2 { font-size: 16px; margin: 0; }
.note-head { justify-content: space-between; align-items: center; gap: 10px; }
.seg { display: inline-flex; border: 1px solid var(--line); border-radius: 8px; overflow: hidden; background: var(--surface); }
.seg button { border: 0; border-radius: 0; height: auto; padding: 5px 12px; font-size: 13px; background: transparent; color: var(--text-2); }
.seg button.on { background: var(--accent-soft); color: var(--accent); font-weight: 600; }
.notes { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 6px; }
.note { text-decoration: none; box-sizing: border-box; width: 100%; height: auto; display: flex; flex-wrap: wrap; gap: 10px; align-items: center; text-align: left; padding: 10px 14px; background: var(--surface); border: 1px solid var(--line); border-radius: 10px; color: var(--text); }
.note.unread { border-left: 4px solid var(--accent); font-weight: 500; }
.subject { flex: 1 1 260px; min-width: 0; overflow-wrap: anywhere; }
.pager { display: flex; align-items: center; justify-content: center; gap: 12px; padding-top: 6px; }
.pager button { height: auto; padding: 6px 14px; font-size: 13px; }
</style>
