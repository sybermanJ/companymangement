<script setup lang="ts">
// Reusable panel for creating, copying, auditing and revoking external collaboration short links.
import { computed, onMounted, reactive, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import {
  createShare,
  listShareLogs,
  listShares,
  revokeShare,
  shareUrl,
  type ShareAccessLog,
  type ShareAuthMode,
  type ShareRow,
  type ShareScope,
  type ShareTargetKind,
} from '../lib/shares'
import { errorText } from '../lib/errors'

const props = defineProps<{
  targetKind?: ShareTargetKind
  targetId?: string
  canCreate?: boolean
  compact?: boolean
}>()

const { t, locale } = useI18n()
const rows = ref<ShareRow[]>([])
const loading = ref(false)
const creating = ref(false)
const showForm = ref(false)
const error = ref('')
const notice = ref('')
const copiedId = ref('')
const openLogsId = ref<string | null>(null)
const logs = ref<ShareAccessLog[]>([])
const logsLoading = ref(false)

const isScoped = computed(() => !!(props.targetKind && props.targetId))
const fmt = computed(
  () => new Intl.DateTimeFormat(locale.value, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' }),
)

const form = reactive<{
  auth_mode: ShareAuthMode
  pin: string
  scope: ShareScope
  expires_in_days: number
  title: string
  external_note: string
}>({
  auth_mode: 'none',
  pin: '',
  scope: props.targetKind === 'project' ? 'read' : 'deliver',
  expires_in_days: 7,
  title: '',
  external_note: '',
})

async function load() {
  loading.value = true
  error.value = ''
  try {
    rows.value = await listShares(props.targetKind, props.targetId)
  } catch (e) {
    error.value = errorText(e, t)
  } finally {
    loading.value = false
  }
}

onMounted(load)
watch(() => [props.targetKind, props.targetId], () => {
  form.scope = props.targetKind === 'project' ? 'read' : 'deliver'
  openLogsId.value = null
  load()
})

async function submit() {
  if (!props.targetKind || !props.targetId) return
  error.value = ''
  notice.value = ''
  creating.value = true
  try {
    const created = await createShare({
      target_kind: props.targetKind,
      target_id: props.targetId,
      auth_mode: form.auth_mode,
      pin: form.auth_mode === 'pin' ? form.pin.trim() : undefined,
      scope: props.targetKind === 'project' ? 'read' : form.scope,
      expires_in_days: Number(form.expires_in_days) || 7,
      title: form.title.trim(),
      external_note: form.external_note.trim(),
    })
    form.pin = ''
    form.title = ''
    form.external_note = ''
    showForm.value = false
    await load()
    await copy(created)
  } catch (e) {
    error.value = errorText(e, t)
  } finally {
    creating.value = false
  }
}

async function copy(r: ShareRow) {
  const url = shareUrl(r.code)
  try {
    await navigator.clipboard.writeText(url)
    copiedId.value = r.id
    notice.value = `${t('share.copied')}：${url}`
    setTimeout(() => {
      if (copiedId.value === r.id) copiedId.value = ''
    }, 2500)
  } catch {
    notice.value = url
  }
}

async function revoke(r: ShareRow) {
  error.value = ''
  notice.value = ''
  try {
    await revokeShare(r.id)
    await load()
  } catch (e) {
    error.value = errorText(e, t)
  }
}

async function toggleLogs(r: ShareRow) {
  if (openLogsId.value === r.id) {
    openLogsId.value = null
    return
  }
  openLogsId.value = r.id
  logsLoading.value = true
  logs.value = []
  try {
    logs.value = await listShareLogs(r.id)
  } catch (e) {
    error.value = errorText(e, t)
  } finally {
    logsLoading.value = false
  }
}

function statusOf(r: ShareRow): 'revoked' | 'expired' | 'active' {
  if (r.revoked_at) return 'revoked'
  if (new Date(r.expires_at).getTime() <= Date.now()) return 'expired'
  return 'active'
}
</script>

<template>
  <section class="stack share-mgr" :class="{ box: compact, card: !compact }">
    <div class="row" style="justify-content: space-between; align-items: center">
      <h3>{{ t('share.title') }}</h3>
      <button v-if="isScoped && canCreate" type="button" :class="{ primary: !showForm }" class="small-btn" @click="showForm = !showForm">
        {{ showForm ? t('common.cancel') : `+ ${t('share.create')}` }}
      </button>
    </div>
    <p class="muted small desc">{{ isScoped ? t('share.intro') : t('share.adminIntro') }}</p>
    <p v-if="notice" class="notice ok small" role="status">{{ notice }}</p>
    <p v-if="error" class="notice error small" role="alert">{{ error }}</p>

    <form v-if="showForm && isScoped && canCreate" class="stack subform" @submit.prevent="submit">
      <div class="grid2">
        <label class="field">{{ t('share.authMode') }}
          <select v-model="form.auth_mode">
            <option value="none">{{ t('share.auth_none') }}</option>
            <option value="pin">{{ t('share.auth_pin') }}</option>
            <option value="login">{{ t('share.auth_login') }}</option>
          </select>
        </label>
        <label v-if="targetKind === 'work_item'" class="field">{{ t('share.scope') }}
          <select v-model="form.scope">
            <option value="deliver">{{ t('share.scope_deliver') }}</option>
            <option value="accept">{{ t('share.scope_accept') }}</option>
            <option value="read">{{ t('share.scope_read') }}</option>
          </select>
        </label>
        <label v-else class="field">{{ t('share.scope') }}
          <input :value="t('share.scope_read')" disabled />
        </label>
        <label v-if="form.auth_mode === 'pin'" class="field">{{ t('share.pin') }}
          <input v-model="form.pin" required minlength="4" maxlength="16" :placeholder="t('share.pinPh')" />
        </label>
        <label class="field">{{ t('share.expiresDays') }}
          <input v-model.number="form.expires_in_days" type="number" min="1" max="365" required />
        </label>
      </div>
      <label class="field">{{ t('share.customTitle') }}
        <input v-model="form.title" maxlength="200" :placeholder="t('share.customTitlePh')" />
      </label>
      <label class="field">{{ t('share.externalNote') }}
        <textarea v-model="form.external_note" rows="2" maxlength="4000" :placeholder="t('share.externalNotePh')" />
      </label>
      <div class="row">
        <button class="primary" type="submit" :disabled="creating">{{ creating ? t('share.creating') : t('share.create') }}</button>
      </div>
    </form>

    <p v-if="loading && !rows.length" class="muted small">{{ t('common.loading') }}</p>
    <p v-else-if="!rows.length" class="muted small">{{ t('share.noShares') }}</p>

    <div v-else class="stack">
      <article v-for="r in rows" :key="r.id" class="share-item" :class="{ dead: statusOf(r) !== 'active' }">
        <div class="row" style="justify-content: space-between; align-items: center">
          <div class="row" style="gap: 6px; align-items: center">
            <code>/s/{{ r.code }}</code>
            <span class="badge" :class="{ accent: statusOf(r) === 'active' }">{{ t(`share.${statusOf(r)}`) }}</span>
            <span class="badge">{{ t(`share.authShort_${r.auth_mode}`) }}</span>
            <span class="badge">{{ t(`share.scopeShort_${r.scope}`) }}</span>
          </div>
          <div class="row" style="gap: 6px">
            <button v-if="statusOf(r) === 'active'" type="button" class="small-btn" @click="copy(r)">
              {{ copiedId === r.id ? t('share.copied') : t('share.copy') }}
            </button>
            <a v-if="statusOf(r) === 'active'" :href="`/s/${r.code}`" target="_blank" rel="noopener" class="btn-link small-btn">{{ t('share.open') }}</a>
            <button type="button" class="small-btn" @click="toggleLogs(r)">
              {{ openLogsId === r.id ? t('share.hideLogs') : t('share.logs') }}
            </button>
            <button v-if="statusOf(r) === 'active'" type="button" class="small-btn danger-btn" @click="revoke(r)">{{ t('share.revoke') }}</button>
          </div>
        </div>
        <div class="muted small meta-line">
          <span v-if="!isScoped">{{ r.target_label }}</span>
          <span v-if="r.title">{{ r.title }}</span>
          <span>{{ t('share.creator') }}：{{ r.created_by_name }}</span>
          <span>{{ t('share.visits', { n: r.access_count }) }}</span>
          <span v-if="r.scope === 'deliver'">{{ t('share.filesUsed', { n: r.uploaded_files, max: r.max_files }) }}</span>
          <span>{{ t('share.expiresAt', { t: fmt.format(new Date(r.expires_at)) }) }}</span>
        </div>

        <div v-if="openLogsId === r.id" class="logs-box">
          <p v-if="logsLoading" class="muted small">{{ t('common.loading') }}</p>
          <p v-else-if="!logs.length" class="muted small">{{ t('share.noLogs') }}</p>
          <ul v-else class="log-list small">
            <li v-for="l in logs" :key="l.id">
              <strong>{{ t(`share.act_${l.action}`) }}</strong>
              <template v-if="l.external_actor"> · {{ l.external_actor }}</template>
              <template v-if="l.detail"> · {{ l.detail }}</template>
              <span class="muted"> · {{ fmt.format(new Date(l.created_at)) }}<template v-if="l.ip"> · {{ l.ip }}</template></span>
            </li>
          </ul>
        </div>
      </article>
    </div>
  </section>
</template>

<style scoped>
h3 { margin: 0; font-size: 15px; }
.small { font-size: 12px; }
.desc { margin: 0; white-space: pre-wrap; }
.box { background: var(--inset); border-radius: 10px; padding: 14px; }
.subform { padding: 12px; border: 1px solid var(--line); border-radius: 8px; background: var(--surface); }
.grid2 { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 10px; }
textarea { padding: 8px 12px; border: 1px solid var(--line-strong); border-radius: 8px; background: var(--surface); color: var(--text); font: inherit; resize: vertical; }
.share-item { border: 1px solid var(--line); border-radius: 8px; padding: 10px 12px; background: var(--surface); display: flex; flex-direction: column; gap: 6px; }
.share-item.dead { opacity: 0.65; }
.meta-line { display: flex; flex-wrap: wrap; gap: 6px 14px; }
code { font-family: ui-monospace, monospace; background: var(--inset); padding: 2px 6px; border-radius: 4px; font-size: 12px; }
.small-btn { height: 28px; padding: 0 10px; font-size: 12px; }
.btn-link { display: inline-flex; align-items: center; border: 1px solid var(--line-strong); border-radius: 8px; text-decoration: none; color: var(--text); background: var(--surface); }
.danger-btn { color: var(--danger); }
.logs-box { border-top: 1px solid var(--inset); padding-top: 8px; }
.log-list { margin: 0; padding-left: 18px; display: flex; flex-direction: column; gap: 4px; }
@media (max-width: 520px) { .grid2 { grid-template-columns: minmax(0, 1fr); } }
</style>
