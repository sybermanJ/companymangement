import { ApiError } from './api'

/** Map an API error to a translated, user-facing message. */
export function errorText(e: unknown, t: (k: string, v?: Record<string, unknown>) => string): string {
  if (e instanceof ApiError) {
    if (e.code === 'too_many_attempts') return t('auth.tooMany')
    if (e.code === 'bad_credentials') return t('auth.wrong')
    if (e.code === 'invalid_token') return t('auth.badLink')
    if (e.code === 'share_revoked') return t('share.revokedMsg')
    if (e.code === 'share_expired') return t('share.expiredMsg')
    if (e.code === 'bad_pin') return t('share.badPinMsg')
    if (e.code === 'target_closed') return t('share.targetClosedMsg')
    if (e.code === 'quota_exceeded') return t('share.quotaExceededMsg')
    if (e.code === 'unsafe_file') return t('share.unsafeFileMsg')
    return t('common.error', { msg: e.message })
  }
  return t('common.error', { msg: String(e) })
}
