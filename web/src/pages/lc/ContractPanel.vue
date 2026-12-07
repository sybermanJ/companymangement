<script setup lang="ts">
// Centered focus modal for one contract: Left details/files/milestones + Right approval sidebar.
import { computed, onMounted, onUnmounted, reactive, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { api, type Item, type Member } from '../../lib/api'
import { errorText } from '../../lib/errors'
import { money, toMinor } from '../../lib/money'
import { me, currentMembership } from '../../lib/session'
import { STATUS_TONE, uploadDocs, type Action, type ApprovalView, type Contract, type Doc, type Milestone } from '../../lib/lifecycle'
import ApprovalTrail from './ApprovalTrail.vue'
import ContractForm from './ContractForm.vue'

const props = defineProps<{ id: string; members: Member[] }>()
const emit = defineEmits<{ close: []; changed: [] }>()
const { t, locale } = useI18n()
type Detail = { contract: Contract; milestones: Milestone[]; documents: Doc[]; actions: Action[]; approval: ApprovalView | null }
const d = ref<Detail | null>(null)
const phases = ref<Item[]>([])
const error = ref('')
const notice = ref('')
const editing = ref(false)
const myId = computed(() => me.value?.user_id ?? '')
const sees = computed(() => !!(currentMembership()?.is_admin || currentMembership()?.is_finance))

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
    d.value = await api.get<Detail>(`/contracts/${props.id}`)
    const p = d.value.contract.project_id
    phases.value = p ? ((await api.get<{ items: Item[] }>(`/projects/${p}`).catch(() => null))?.items.filter((i) => i.kind === 'phase') ?? []) : []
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
const c = computed(() => d.value?.contract)
const runs = computed(() => !!c.value && (c.value.owner_id === myId.value || c.value.created_by === myId.value || sees.value))
const myTurn = computed(() => !!c.value && c.value.status === 'in_approval' && c.value.waiting_for.includes(myId.value))
const signedOn = ref(new Date().toISOString().slice(0, 10))
const ms = reactive({ title: '', phase_id: '', due_on: '', amount: '' })
const docLabel = ref('signed')
const pct = computed(() => (c.value && c.value.amount_minor > 0 ? Math.round((c.value.settled_minor * 100) / c.value.amount_minor) : null))
function addMilestone() {
  const cur = c.value!
  run(() => api.post(`/contracts/${cur.id}/milestones`, { title: ms.title, phase_id: ms.phase_id || null, due_on: ms.due_on || null, amount_minor: ms.amount ? toMinor(ms.amount, cur.currency) : 0 }), t('work.saved'))
    .then(() => Object.assign(ms, { title: '', phase_id: '', due_on: '', amount: '' }))
}
</script>

<template>
  <Teleport to="body">
    <div class="modal-backdrop" role="presentation" @click.self="emit('close')">
      <section class="modal-card" role="dialog" aria-modal="true" :aria-label="c?.key ?? ''">
        <header class="modal-head">
          <div style="min-width: 0">
            <div class="row meta-row">
              <span class="badge">{{ c?.key }}</span>
              <span class="muted small">{{ c ? t(`lc.ck_${c.kind}`) : '' }}</span>
              <span v-if="c" class="pill" :class="STATUS_TONE[c.status]">{{ t(`lc.s_${c.status}`) }}</span>
              <strong v-if="c && !editing" class="amount">{{ money(c.amount_minor, c.currency, locale) }}</strong>
              <span v-if="c && !editing && pct !== null" class="muted small">{{ t('lc.settledPct', { pct, amount: money(c.settled_minor, c.currency, locale) }) }}</span>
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
            <ContractForm :members="members" :contract="c" @saved="editing = false; run(async () => undefined)" @cancel="editing = false" />
          </div>

          <div v-else class="modal-cols">
            <div class="col-main stack">
              <dl class="facts">
                <div class="fact"><dt>{{ t('lc.counterparty') }}</dt><dd>{{ c.counterparty || '—' }}</dd></div>
                <div class="fact"><dt>{{ t('lc.project') }}</dt><dd><RouterLink v-if="c.project_id" :to="`/projects/${c.project_id}?tab=file`" @click="emit('close')">{{ c.project_key }} {{ c.project_name }}</RouterLink><template v-else>—</template></dd></div>
                <div class="fact"><dt>{{ t('lc.owner') }}</dt><dd>{{ c.owner_name }}</dd></div>
                <div class="fact"><dt>{{ t('lc.term') }}</dt><dd>{{ c.starts_on ?? '—' }} → {{ c.ends_on ?? '—' }}</dd></div>
                <div v-if="c.signed_on" class="fact full"><dt>{{ t('lc.signedOn') }}</dt><dd>{{ c.signed_on }}</dd></div>
              </dl>
              <p v-if="c.summary" class="why-box why">{{ c.summary }}</p>

              <section class="stack">
                <h3>{{ t('lc.files') }}</h3>
                <ul v-if="d.documents.length" class="files">
                  <li v-for="doc in d.documents" :key="doc.id"><a :href="`/api/v1/documents/${doc.id}`" target="_blank" rel="noopener">{{ doc.file_name }}</a> <span class="muted small">{{ doc.label ? t(`lc.l_${doc.label}`, doc.label) : '' }} v{{ doc.version }} · {{ doc.uploaded_by_name }} · {{ new Date(doc.created_at).toLocaleDateString(locale) }}</span></li>
                </ul>
                <p v-else class="muted small">{{ t('lc.noFiles') }}</p>
                <div v-if="runs" class="row">
                  <select v-model="docLabel" :aria-label="t('lc.fileKind')"><option value="draft">{{ t('lc.l_draft') }}</option><option value="signed">{{ t('lc.l_signed') }}</option><option value="amendment">{{ t('lc.l_amendment') }}</option><option value="invoice">{{ t('lc.l_invoice') }}</option><option value="acceptance">{{ t('lc.l_acceptance') }}</option></select>
                  <input type="file" multiple :aria-label="t('lc.files')" @change="(e) => { const fs = (e.target as HTMLInputElement).files; if (fs?.length) run(() => uploadDocs(`contracts/${c!.id}`, docLabel, fs), t('work.saved')) }" />
                </div>
                <p class="muted small">{{ t('lc.versionHint') }}</p>
              </section>

              <section class="stack">
                <h3>{{ t('lc.milestones') }}</h3>
                <div v-if="d.milestones.length" class="table-wrap">
                  <table>
                    <thead><tr><th>{{ t('lc.milestone') }}</th><th>{{ t('lc.phase') }}</th><th>{{ t('flow.due') }}</th><th class="num">{{ t('lc.amount') }}</th><th>{{ t('org.status') }}</th></tr></thead>
                    <tbody>
                      <tr v-for="m in d.milestones" :key="m.id">
                        <td>{{ m.title }}</td><td>{{ m.phase_title ?? '—' }}</td><td>{{ m.due_on ?? '—' }}</td><td class="num">{{ money(m.amount_minor, c.currency, locale) }}</td>
                        <td>
                          <select v-if="runs" :value="m.status" :aria-label="t('org.status')" @change="run(() => api.post(`/milestones/${m.id}/status`, { status: ($event.target as HTMLSelectElement).value }), t('work.saved'))">
                            <option v-for="s in ['planned', 'invoiced', 'settled']" :key="s" :value="s">{{ t(`lc.m_${s}`) }}</option>
                          </select>
                          <span v-else>{{ t(`lc.m_${m.status}`) }}</span>
                          <div v-if="m.settled_on" class="muted small">{{ m.settled_on }}</div>
                        </td>
                      </tr>
                    </tbody>
                  </table>
                </div>
                <form v-if="runs" class="stack box" @submit.prevent="addMilestone">
                  <label class="field">{{ t('lc.milestone') }}<input v-model="ms.title" required maxlength="300" :placeholder="t('lc.milestonePh')" /></label>
                  <div class="row">
                    <label class="field grow">{{ t('lc.phase') }}<select v-model="ms.phase_id"><option value="">—</option><option v-for="p in phases" :key="p.id" :value="p.id">{{ p.title }}</option></select></label>
                    <label class="field">{{ t('flow.due') }}<input v-model="ms.due_on" type="date" /></label>
                    <label class="field" style="flex: 0 1 120px">{{ t('lc.amount') }}<input v-model="ms.amount" type="number" min="0" step="0.01" /></label>
                    <button type="submit" style="align-self: flex-end">+ {{ t('lc.addMilestone') }}</button>
                  </div>
                </form>
              </section>
            </div>

            <aside class="col-side stack">
              <h3>{{ t('lc.approvalTitle') }}</h3>
              <ApprovalTrail :approval="d.approval" :actions="d.actions" :my-turn="myTurn" :members="members" :me="myId" :applicant="c.owner_id" @decide="(b) => run(() => api.post(`/contracts/${c!.id}/decide`, b), t('lc.decided'))" />
            </aside>
          </div>

          <footer v-if="runs && !editing && ['draft', 'returned', 'approved', 'signed'].includes(c.status)" class="row modal-foot">
            <button v-if="c.status === 'draft' || c.status === 'returned'" type="button" @click="editing = true">{{ t('lc.edit') }}</button>
            <button v-if="c.status === 'draft' || c.status === 'returned'" class="primary" type="button" @click="run(() => api.post(`/contracts/${c!.id}/submit`), t('lc.submitted'))">{{ t('lc.submitContract') }}</button>
            <template v-if="c.status === 'approved'">
              <label class="field">{{ t('lc.signedOn') }}<input v-model="signedOn" type="date" /></label>
              <button class="primary" type="button" style="align-self: flex-end" @click="run(() => api.post(`/contracts/${c!.id}/status`, { status: 'signed', signed_on: signedOn }), t('lc.s_signed'))">{{ t('lc.markSigned') }}</button>
            </template>
            <template v-if="c.status === 'signed'">
              <button class="primary" type="button" @click="run(() => api.post(`/contracts/${c!.id}/status`, { status: 'completed' }), t('lc.s_completed'))">{{ t('lc.markCompleted') }}</button>
              <button type="button" @click="run(() => api.post(`/contracts/${c!.id}/status`, { status: 'terminated' }), t('lc.s_terminated'))">{{ t('lc.markTerminated') }}</button>
            </template>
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
.why-box { padding: 10px 14px; border-radius: 8px; border: 1px solid var(--line); margin: 0; }
.why { white-space: pre-wrap; font-size: 13px; }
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
