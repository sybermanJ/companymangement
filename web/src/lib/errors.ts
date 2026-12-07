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
    if (e.code === 'deliverables_missing') return t('ui.deliverablesMissing')
    if (e.code === 'invalid_transition') return t('ui.invalidTransition')
    if (e.code === 'conflict' && e.message.toLowerCase().includes('dependency')) return t('ui.depExists')
    if (e.message.toLowerCase().includes('depend on itself')) return t('ui.depSelf')
    if (e.message.toLowerCase().includes('applicant cannot approve')) return t('ui.applicantNotAllowed')
    if (e.message.toLowerCase().includes('no approver available')) return t('ui.noApproverAvailable')
    if (e.code === 'conflict' && e.message.toLowerCase().includes('rate for that pair')) return t('ui.fxDupPairDate')
    if (e.message.toLowerCase().includes('currencies must differ')) return t('ui.fxSameCcy')
    if (e.message.toLowerCase().includes('rate must be')) return t('ui.fxBadRate')
    return t('common.error', { msg: e.message })
  }
  return t('common.error', { msg: String(e) })
}
