// Client for external collaboration short links (internal management + public views).
import { api, ApiError, type Attachment, type Spec } from './api'

export type ShareTargetKind = 'project' | 'work_item'
export type ShareAuthMode = 'none' | 'pin' | 'login'
export type ShareScope = 'read' | 'deliver' | 'accept'

export interface ShareRow {
  id: string
  code: string
  target_kind: ShareTargetKind
  target_id: string
  target_label: string
  auth_mode: ShareAuthMode
  scope: ShareScope
  title: string
  external_note: string
  max_files: number
  max_bytes: number
  expires_at: string
  revoked_at: string | null
  access_count: number
  last_access_at: string | null
  uploaded_files: number
  uploaded_bytes: number
  created_by: string
  created_by_name: string
  created_at: string
}

export interface ShareAccessLog {
  id: string
  action: 'view' | 'unlock' | 'deliver' | 'upload' | 'accept'
  external_actor: string
  ip: string
  detail: string
  created_at: string
}

export interface PublicShareMeta {
  code: string
  tenant_name: string
  target_kind: ShareTargetKind
  auth_mode: ShareAuthMode
  scope: ShareScope
  title: string
  external_note?: string
  expires_at: string
  max_files?: number
  max_bytes?: number
  uploaded_files?: number
  uploaded_bytes?: number
}

export interface PublicPlanItem {
  id: string
  parent_id: string | null
  kind: 'phase' | 'task' | 'milestone'
  key: string | null
  title: string
  status: string
  planned_start: string | null
  planned_end: string | null
  progress_pct: number
  sort_order: number
}

export interface PublicProjectView {
  key: string
  name: string
  status: string
  planned_start: string | null
  planned_end: string | null
  items: PublicPlanItem[]
}

export interface PublicAttachment {
  id: string
  kind: string
  file_name: string
  size_bytes: number
  from_external: boolean
  external_actor: string
  created_at: string
}

export interface PublicSubmission {
  id: string
  spec_id: string
  attachment_id: string | null
  value: string
  from_external: boolean
  external_actor: string
  created_at: string
}

export interface PublicEvent {
  id: string
  kind: string
  external_actor: string
  payload: Record<string, unknown>
  created_at: string
}

export interface PublicItemView {
  key: string | null
  title: string
  kind: string
  status: string
  is_open: boolean
  planned_start: string | null
  planned_end: string | null
  progress_pct: number
  specs: Spec[]
  attachments: PublicAttachment[]
  submissions: PublicSubmission[]
  events: PublicEvent[]
}

export interface PublicShareResponse {
  status: 'ok' | 'pin_required' | 'login_required'
  share: PublicShareMeta
  project?: PublicProjectView
  item?: PublicItemView
}

/** Build a shareable URL using the current browser origin (avoids localhost leaks behind reverse proxies). */
export function shareUrl(code: string): string {
  return `${window.location.origin}/s/${encodeURIComponent(code)}`
}

export function publicAttachmentUrl(code: string, attId: string): string {
  return `/api/v1/public/shares/${encodeURIComponent(code)}/attachments/${encodeURIComponent(attId)}`
}

export const listShares = (targetKind?: ShareTargetKind, targetId?: string) => {
  const q = targetKind && targetId ? `?target_kind=${encodeURIComponent(targetKind)}&target_id=${encodeURIComponent(targetId)}` : ''
  return api.get<ShareRow[]>(`/shares${q}`)
}

export const createShare = (body: {
  target_kind: ShareTargetKind
  target_id: string
  auth_mode: ShareAuthMode
  pin?: string
  scope: ShareScope
  title?: string
  external_note?: string
  expires_in_days?: number
}) => api.post<ShareRow>('/shares', body)

export const revokeShare = (id: string) => api.post<ShareRow>(`/shares/${encodeURIComponent(id)}/revoke`)

export const listShareLogs = (id: string) => api.get<ShareAccessLog[]>(`/shares/${encodeURIComponent(id)}/logs`)

export const setAttachmentExternal = (id: string, visible: boolean) =>
  api.put<Attachment>(`/attachments/${encodeURIComponent(id)}/external`, { visible })

export const fetchPublicShare = (code: string) =>
  api.get<PublicShareResponse>(`/public/shares/${encodeURIComponent(code)}`)

export const unlockPublicShare = (code: string, pin: string) =>
  api.post<void>(`/public/shares/${encodeURIComponent(code)}/unlock`, { pin })

export const deliverPublicShare = (
  code: string,
  body: { external_actor: string; spec_id?: string; value?: string; note?: string },
) => api.post<void>(`/public/shares/${encodeURIComponent(code)}/deliverables`, body)

export const acceptPublicShare = (
  code: string,
  body: { external_actor: string; decision: 'approved' | 'changes_requested'; note: string },
) => api.post<void>(`/public/shares/${encodeURIComponent(code)}/accept`, body)

export async function uploadPublicShareFiles(
  code: string,
  externalActor: string,
  files: File[],
  specId?: string,
): Promise<PublicAttachment[]> {
  const form = new FormData()
  form.append('external_actor', externalActor)
  if (specId) form.append('spec_id', specId)
  for (const f of files) form.append('file', f, f.name)
  const res = await fetch(`/api/v1/public/shares/${encodeURIComponent(code)}/attachments`, {
    method: 'POST',
    body: form,
    headers: { 'X-Requested-With': 'cm' },
    credentials: 'same-origin',
  })
  const data = await res.json().catch(() => ({}))
  if (!res.ok) throw new ApiError(res.status, data.code ?? 'error', data.message ?? res.statusText)
  return data as PublicAttachment[]
}
