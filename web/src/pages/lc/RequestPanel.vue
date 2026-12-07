<script setup lang="ts">
// Centered focus modal for one expense/fund/trip request:
// Left main content (facts, justification, line items, files, trip bookings/costs)
// + Right approval sidebar (approval trail & decision controls side-by-side).
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { api, type Item, type Member } from '../../lib/api'
import { errorText } from '../../lib/errors'
import { money } from '../../lib/money'
import { me, currentMembership } from '../../lib/session'
import { STATUS_TONE, uploadDocs, type Action, type ApprovalView, type Claim, type Doc, type Line } from '../../lib/lifecycle'
import ApprovalTrail from './ApprovalTrail.vue'
import RequestForm from './RequestForm.vue'

const props = defineProps<{ id: string; members: Member[] }>()
const emit = defineEmits<{ close: []; changed: []; open: [id: string]; fileFor: [trip: Claim] }>()
const { t, locale } = useI18n()
type Detail = { claim: Claim; lines: Line[]; documents: Doc[]; actions: Action[]; approval: ApprovalView | null; children: Claim[]; bookings: Item[]; travellers: { id: string; name: string }[] }
const d = ref<Detail | null>(null)
const error = ref('')
const notice = ref('')
const editing = ref(false)
const payRef = ref('')
const booking = ref({ to_user: '', title: '', due_on: '' })
const myId = computed(() => me.value?.user_id ?? '')
const money_ = computed(() => !!(currentMembership()?.is_admin || currentMembership()?.is_finance))

function onKey(e: KeyboardEvent) {
  if (e.key === 'Escape') emit('close')
}
onMounted(() => {
  window.addEventListener('keydown', onKey)
  document.body.style.overflow = 'hidden'
})
onUnmounted(() => {
  window.removeEventListener('keydown', onKey)
  document.body.style.overflow = ''
})

async function load() {
  error.value = ''
  try {
    d.value = await api.get<Detail>(`/claims/${props.id}`)
  } catch (e) {
    error.value = errorText(e, t)
  }
}
watch(() => props.id, () => { editing.value = false; notice.value = ''; load() }, { immediate: true })

async function run(fn: () => Promise<unknown>, ok?: string) {
  error.value = ''
  notice.value = ''
  try {
    await fn()
    if (ok) notice.value = ok
    await load()
    emit('changed')
  } catch (e) {
    error.value = e instanceof Error && !('status' in e) ? t('common.error', { msg: e.message }) : errorText(e, t)
  }
}
const c = computed(() => d.value?.claim)
const mine = computed(() => c.value?.applicant_id === myId.value)
const myTurn = computed(() => !!c.value && c.value.status === 'in_approval' && c.value.waiting_for.includes(myId.value))
const canBook = computed(() => !!c.value && c.value.kind === 'trip' && c.value.status === 'approved' && (mine.value || c.value.travellers.includes(myId.value) || money_.value))
const hasFooterActions = computed(() => {
  if (!c.value || editing.value) return false
  return (
    (mine.value && ['draft', 'returned', 'in_approval', 'paid'].includes(c.value.status)) ||
    (money_.value && c.value.status === 'approved' && c.value.kind !== 'trip') ||
    (mine.value && c.value.kind === 'trip' && c.value.status === 'approved')
  )
})
const decide = (b: object) => run(() => api.post(`/claims/${props.id}/decide`, b), t('lc.decided'))
const total = computed(() => (c.value ? money(c.value.amount_minor, c.value.currency, locale.value) : ''))
const docLabel = ref('receipt')
const fmtDate = (s: string | null) => s ?? '—'
</script>

<template>
  <Teleport to="body">
    <div class="modal-backdrop" role="presentation" @click.self="emit('close')">
      <section class="modal-card" role="dialog" aria-modal="true" :aria-label="c?.key ?? ''">
        <header class="modal-head">
          <div style="min-width: 0">
            <div class="row meta-row">
              <span class="badge">{{ c?.key }}</span>
              <span class="muted small">{{ c ? t(`lc.k_${c.kind}`) : '' }}</span>
              <span v-if="c" class="pill" :class="STATUS_TONE[c.status]">{{ t(`lc.s_${c.status}`) }}</span>
              <strong v-if="c && !editing" class="amount">{{ total }}</strong>
              <span v-if="c && !editing && c.project_currency && c.project_currency !== c.currency && c.project_amount_minor !== null" class="muted small">≈ {{ money(c.project_amount_minor, c.project_currency, locale) }}</span>
            </div>
            <h2 class="modal-title">{{ c?.title }}</h2>
          </div>
          <button type="button" class="close-btn" :aria-label="t('work.close')" @click="emit('close')">✕</button>
        </header>

        <div v-if="error || notice" class="modal-banners stack">
          <p v-if="error" class="notice error small" role="alert">{{ error }}</p>
          <p v-if="notice" class="notice ok small" role="status">{{ notice }}</p>
        </div>

        <template v-if="d && c">
          <div v-if="editing" class="edit-scroll">
            <RequestForm :members="members" :claim="c" :lines="d.lines" @saved="editing = false; run(async () => undefined)" @cancel="editing = false" />
          </div>

          <div v-else class="modal-cols">
            <!-- Left: facts, justification, lines, documents, trip bookings -->
            <div class="col-main stack">
              <dl class="facts">
                <div class="fact"><dt>{{ t('lc.applicant') }}</dt><dd>{{ c.applicant_name }}</dd></div>
                <div class="fact"><dt>{{ t('lc.project') }}</dt><dd><RouterLink v-if="c.project_id" :to="`/projects/${c.project_id}?tab=file`" @click="emit('close')">{{ c.project_key }} {{ c.project_name }}</RouterLink><template v-else>{{ t('lc.noProject') }}</template></dd></div>
                <div class="fact"><dt>{{ t('lc.phase') }}</dt><dd>{{ c.phase_title ?? '—' }}</dd></div>
                <div v-if="c.parent_id" class="fact"><dt>{{ t('lc.forTrip') }}</dt><dd><a href="#" @click.prevent="emit('open', c.parent_id!)">{{ c.parent_key }}</a></dd></div>
                <div v-if="c.payee" class="fact"><dt>{{ t('lc.payee') }}</dt><dd>{{ c.payee }}</dd></div>
                <template v-if="c.kind === 'trip'">
                  <div class="fact"><dt>{{ t('lc.destination') }}</dt><dd>{{ c.destination }}</dd></div>
                  <div class="fact"><dt>{{ t('lc.dates') }}</dt><dd>{{ fmtDate(c.depart_on) }} → {{ fmtDate(c.return_on) }}</dd></div>
                  <div class="fact full"><dt>{{ t('lc.travellers') }}</dt><dd>{{ d.travellers.map((x) => x.name).join('、') || '—' }}</dd></div>
                </template>
                <div v-if="c.paid_at" class="fact full"><dt>{{ t('lc.paidRef') }}</dt><dd>{{ c.payment_ref || '—' }} · {{ new Date(c.paid_at).toLocaleDateString(locale) }}</dd></div>
              </dl>

              <div class="why-box">
                <div class="muted small">{{ t('lc.justification') }}</div>
                <p class="why">{{ c.justification || '—' }}</p>
              </div>

              <div v-if="d.lines.length" class="table-wrap">
                <table>
                  <thead><tr><th>{{ t('flow.date') }}</th><th>{{ t('lc.category') }}</th><th>{{ t('work.description') }}</th><th class="num">{{ t('lc.amount') }}</th></tr></thead>
                  <tbody><tr v-for="l in d.lines" :key="l.id"><td>{{ l.spent_on ?? '' }}</td><td>{{ t(`lc.c_${l.category}`) }}</td><td>{{ l.description }}</td><td class="num">{{ money(l.amount_minor, c.currency, locale) }}</td></tr></tbody>
                </table>
              </div>

              <section class="stack">
                <h3>{{ t('lc.files') }}</h3>
                <ul v-if="d.documents.length" class="files">
                  <li v-for="doc in d.documents" :key="doc.id"><a :href="`/api/v1/documents/${doc.id}`" target="_blank" rel="noopener">{{ doc.file_name }}</a> <span class="muted small">{{ doc.label ? t(`lc.l_${doc.label}`, doc.label) : '' }}<template v-if="doc.version > 1"> v{{ doc.version }}</template> · {{ doc.uploaded_by_name }}</span></li>
                </ul>
                <p v-else class="muted small">{{ t('lc.noFiles') }}</p>
                <div v-if="mine || c.travellers.includes(myId) || money_" class="row">
                  <select v-model="docLabel" :aria-label="t('lc.fileKind')"><option value="receipt">{{ t('lc.l_receipt') }}</option><option value="invoice">{{ t('lc.l_invoice') }}</option><option value="ticket">{{ t('lc.l_ticket') }}</option><option value="quote">{{ t('lc.l_quote') }}</option><option value="payment">{{ t('lc.l_payment') }}</option></select>
                  <input type="file" multiple :aria-label="t('lc.files')" @change="(e) => { const fs = (e.target as HTMLInputElement).files; if (fs?.length) run(() => uploadDocs(`claims/${c!.id}`, docLabel, fs), t('work.saved')) }" />
                </div>
              </section>

              <section v-if="c.kind === 'trip'" class="stack box">
                <h3>{{ t('lc.bookings') }}</h3>
                <ul v-if="d.bookings.length" class="files">
                  <li v-for="b in d.bookings" :key="b.id"><RouterLink :to="`/my?item=${b.id}`" @click="emit('close')">{{ b.key }} {{ b.title }}</RouterLink> <span class="muted small">{{ b.holder_name }} · {{ t(`work.s_${b.status}`) }}</span></li>
                </ul>
                <p v-else class="muted small">{{ t('lc.noBookings') }}</p>
                <form v-if="canBook" class="stack" @submit.prevent="run(() => api.post(`/claims/${c!.id}/bookings`, { ...booking, due_on: booking.due_on || null }), t('lc.bookingSent')).then(() => (booking = { to_user: '', title: '', due_on: '' }))">
                  <label class="field">{{ t('lc.bookingWhat') }}<input v-model="booking.title" required maxlength="300" :placeholder="t('lc.bookingPh')" /></label>
                  <div class="row">
                    <label class="field grow">{{ t('lc.bookingWho') }}<select v-model="booking.to_user" required><option value="" disabled>{{ t('org.choose') }}</option><option v-for="m in members.filter((x) => x.status === 'active')" :key="m.user_id" :value="m.user_id">{{ m.display_name }}</option></select></label>
                    <label class="field">{{ t('flow.due') }}<input v-model="booking.due_on" type="date" /></label>
                    <button class="primary" type="submit" style="align-self: flex-end">{{ t('lc.delegateBooking') }}</button>
                  </div>
                </form>
                <h3>{{ t('lc.tripCosts') }}</h3>
                <ul v-if="d.children.length" class="files">
                  <li v-for="x in d.children" :key="x.id"><a href="#" @click.prevent="emit('open', x.id)">{{ x.key }} {{ x.title }}</a> <span class="muted small">{{ money(x.amount_minor, x.currency, locale) }} · {{ t(`lc.s_${x.status}`) }}</span></li>
                </ul>
                <div><button v-if="c.status === 'approved' || c.status === 'closed'" type="button" @click="emit('fileFor', c)">+ {{ t('lc.fileTripCost') }}</button></div>
              </section>
            </div>

            <!-- Right: Approval trail & decision panel always visible side-by-side -->
            <aside class="col-side stack">
              <h3>{{ t('lc.approvalTitle') }}</h3>
              <ApprovalTrail :approval="d.approval" :actions="d.actions" :my-turn="myTurn" :members="members" :me="myId" :applicant="c.applicant_id" @decide="decide" />
            </aside>
          </div>

          <footer v-if="hasFooterActions" class="row modal-foot">
            <button v-if="mine && (c.status === 'draft' || c.status === 'returned')" type="button" @click="editing = true">{{ t('lc.edit') }}</button>
            <button v-if="mine && (c.status === 'draft' || c.status === 'returned')" class="primary" type="button" @click="run(() => api.post(`/claims/${c!.id}/submit`), t('lc.submitted'))">{{ t('lc.submit') }}</button>
            <button v-if="mine && ['draft', 'returned', 'in_approval'].includes(c.status)" type="button" @click="run(() => api.post(`/claims/${c!.id}/cancel`, {}), t('lc.s_cancelled'))">{{ t('lc.withdraw') }}</button>
            <template v-if="money_ && c.status === 'approved' && c.kind !== 'trip'">
              <input v-model="payRef" :placeholder="t('lc.payRefPh')" :aria-label="t('lc.paidRef')" maxlength="200" style="flex: 0 1 260px" />
              <button class="primary" type="button" @click="run(() => api.post(`/claims/${c!.id}/pay`, { reference: payRef }), t('lc.paidDone'))">{{ t('lc.pay') }}</button>
            </template>
            <button v-if="mine && c.status === 'paid'" class="primary" type="button" @click="run(() => api.post(`/claims/${c!.id}/close`, {}), t('lc.s_closed'))">{{ t('lc.confirmReceipt') }}</button>
            <button v-if="mine && c.kind === 'trip' && c.status === 'approved'" type="button" @click="run(() => api.post(`/claims/${c!.id}/close`, {}), t('lc.s_closed'))">{{ t('lc.closeTrip') }}</button>
          </footer>
        </template>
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
  width: min(1020px, 100%);
  height: min(86vh, 820px);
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
.meta-row { gap: 8px; align-items: center; margin-bottom: 4px; }
.modal-title { margin: 0; font-size: 20px; line-height: 1.3; overflow-wrap: anywhere; }
.close-btn { height: 32px; padding: 0 10px; flex-shrink: 0; }
.amount { font-size: 18px; }
.modal-banners { flex: 0 0 auto; padding: 10px 22px 0; gap: 6px; }
.edit-scroll { flex: 1 1 auto; overflow-y: auto; padding: 18px 22px; }
.modal-cols {
  flex: 1 1 auto;
  min-height: 0;
  display: grid;
  grid-template-columns: minmax(0, 1fr) 340px;
}
.col-main {
  min-width: 0;
  min-height: 0;
  overflow-y: auto;
  padding: 18px 22px 22px;
  border-right: 1px solid var(--line);
}
.col-side {
  min-width: 0;
  min-height: 0;
  overflow-y: auto;
  background: var(--inset);
  padding: 18px 18px 22px;
}
.modal-foot {
  flex: 0 0 auto;
  padding: 12px 22px;
  border-top: 1px solid var(--line);
  background: var(--surface);
}
h3 { margin: 0; font-size: 14px; }
.small { font-size: 12px; }
.facts { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 10px 14px; margin: 0; padding: 12px 14px; border-radius: 10px; background: var(--inset); }
.fact { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
.fact.full { grid-column: 1 / -1; }
.facts dt { color: var(--text-3); font-size: 12px; }
.facts dd { margin: 0; overflow-wrap: anywhere; font-size: 13px; }
.why-box { padding: 10px 14px; border-radius: 8px; border: 1px solid var(--line); }
.why { margin: 4px 0 0; white-space: pre-wrap; font-size: 13px; }
.box { background: var(--inset); border-radius: 10px; padding: 14px; }
.files { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 6px; }
.num { text-align: right; }
.grow { flex: 1 1 160px; }
@media (max-width: 820px) {
  .modal-backdrop { padding: 0; }
  .modal-card { width: 100%; height: 100vh; border-radius: 0; }
  .modal-cols { grid-template-columns: minmax(0, 1fr); overflow-y: auto; }
  .col-main { border-right: 0; border-bottom: 1px solid var(--line); overflow: visible; }
  .col-side { overflow: visible; }
}
@media (max-width: 520px) { .facts { grid-template-columns: minmax(0, 1fr); } }
</style>
