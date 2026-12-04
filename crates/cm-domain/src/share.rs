//! Pure business rules for external collaboration short links.
//!
//! Short links expose a strictly scoped view of a single project or work item
//! to people outside the company (or as authenticated shortcuts internally).
//! Access authentication (`AuthMode`) and allowed operations (`ShareScope`) are
//! orthogonal.

use serde::{Deserialize, Serialize};

/// Base58-like unambiguous alphabet (no 0/O/1/l/I) for human-friendly short codes.
pub const CODE_ALPHABET: &[u8] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
pub const CODE_LEN: usize = 10;

/// Maximum single-file upload size for external collaborators (50 MB).
pub const EXTERNAL_MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;
/// Default per-share upload quota: 20 files, 200 MB total.
pub const DEFAULT_MAX_FILES: i32 = 20;
pub const DEFAULT_MAX_BYTES: i64 = 200 * 1024 * 1024;
/// Distinct client IPs in 24h before warning the link creator of wide sharing.
pub const SPREAD_ALERT_IP_THRESHOLD: i64 = 15;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetKind {
    Project,
    WorkItem,
}

impl TargetKind {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "project" => Some(Self::Project),
            "work_item" => Some(Self::WorkItem),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::WorkItem => "work_item",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMode {
    /// Link itself is the capability token.
    None,
    /// Requires a short PIN (access code) verified via a scoped cookie.
    Pin,
    /// Requires an active company account session in the link's tenant.
    Login,
}

impl AuthMode {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "none" => Some(Self::None),
            "pin" => Some(Self::Pin),
            "login" => Some(Self::Login),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Pin => "pin",
            Self::Login => "login",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareScope {
    /// Read-only sanitized view.
    Read,
    /// View + submit deliverables / upload files (never closes the item).
    Deliver,
    /// View + submit customer acceptance or change-request feedback.
    Accept,
}

impl ShareScope {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "read" => Some(Self::Read),
            "deliver" => Some(Self::Deliver),
            "accept" => Some(Self::Accept),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Deliver => "deliver",
            Self::Accept => "accept",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareAction {
    View,
    Deliver,
    Accept,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessDecision {
    Allow,
    NeedPin,
    NeedLogin,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ShareError {
    #[error("this share link has been revoked")]
    Revoked,
    #[error("this share link has expired")]
    Expired,
    #[error("this share link is no longer active")]
    CreatorInactive,
    #[error("this item is closed and no longer accepts external submissions")]
    TargetClosed,
    #[error("this share link does not allow that action")]
    ActionNotAllowed,
    #[error("upload quota for this share link has been reached")]
    QuotaExceeded,
    #[error("project share links only support read-only scope")]
    InvalidScopeForTarget,
    #[error("a 4–16 character PIN is required for PIN-protected links")]
    InvalidPin,
    #[error("this file type is not allowed for external uploads")]
    UnsafeFileType,
}

/// Format random bytes into a fixed-length unambiguous short code.
pub fn encode_code(random: &[u8; CODE_LEN]) -> String {
    random
        .iter()
        .map(|b| CODE_ALPHABET[(*b as usize) % CODE_ALPHABET.len()] as char)
        .collect()
}

/// Validate short-code syntax before hitting the database.
pub fn valid_code(code: &str) -> bool {
    (6..=32).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Validate creation parameters for a new share link.
pub fn validate_config(
    target: TargetKind,
    auth_mode: AuthMode,
    scope: ShareScope,
    pin: Option<&str>,
) -> Result<(), ShareError> {
    if target == TargetKind::Project && scope != ShareScope::Read {
        return Err(ShareError::InvalidScopeForTarget);
    }
    if auth_mode == AuthMode::Pin {
        let p = pin.map(str::trim).unwrap_or("");
        let len = p.chars().count();
        if !(4..=16).contains(&len) {
            return Err(ShareError::InvalidPin);
        }
    }
    Ok(())
}

/// Determine whether a caller may access a share link given its lifecycle state
/// and the caller's authentication context.
pub fn check_access(
    revoked: bool,
    expired: bool,
    creator_active: bool,
    auth_mode: AuthMode,
    logged_in_same_tenant: bool,
    pin_verified: bool,
) -> Result<AccessDecision, ShareError> {
    if revoked {
        return Err(ShareError::Revoked);
    }
    if expired {
        return Err(ShareError::Expired);
    }
    if !creator_active {
        return Err(ShareError::CreatorInactive);
    }
    match auth_mode {
        AuthMode::None => Ok(AccessDecision::Allow),
        AuthMode::Pin => {
            if pin_verified {
                Ok(AccessDecision::Allow)
            } else {
                Ok(AccessDecision::NeedPin)
            }
        }
        AuthMode::Login => {
            if logged_in_same_tenant {
                Ok(AccessDecision::Allow)
            } else {
                Ok(AccessDecision::NeedLogin)
            }
        }
    }
}

/// Check whether a specific action is permitted by the link's scope and target state.
pub fn check_action(
    scope: ShareScope,
    action: ShareAction,
    target_open: bool,
) -> Result<(), ShareError> {
    match action {
        ShareAction::View => Ok(()),
        ShareAction::Deliver => {
            if scope != ShareScope::Deliver {
                return Err(ShareError::ActionNotAllowed);
            }
            if !target_open {
                return Err(ShareError::TargetClosed);
            }
            Ok(())
        }
        ShareAction::Accept => {
            if scope != ShareScope::Accept {
                return Err(ShareError::ActionNotAllowed);
            }
            if !target_open {
                return Err(ShareError::TargetClosed);
            }
            Ok(())
        }
    }
}

/// Check per-link cumulative file count and byte quotas before accepting uploads.
pub fn check_upload_quota(
    current_files: i64,
    current_bytes: i64,
    add_files: i64,
    add_bytes: i64,
    max_files: i32,
    max_bytes: i64,
) -> Result<(), ShareError> {
    if current_files + add_files > i64::from(max_files) {
        return Err(ShareError::QuotaExceeded);
    }
    if current_bytes.saturating_add(add_bytes) > max_bytes {
        return Err(ShareError::QuotaExceeded);
    }
    Ok(())
}

/// Reject active web content and executables on external uploads.
pub fn check_external_file(file_name: &str, mime: &str) -> Result<(), ShareError> {
    let ext = file_name
        .rsplit('.')
        .next()
        .filter(|_| file_name.contains('.'))
        .unwrap_or("")
        .to_ascii_lowercase();
    const BLOCKED_EXT: &[&str] = &[
        "html", "htm", "xhtml", "svg", "svgz", "js", "mjs", "cjs", "exe", "msi", "bat", "cmd",
        "ps1", "sh", "dll", "com", "scr", "vbs", "php", "jsp", "asp", "aspx", "jar",
    ];
    if BLOCKED_EXT.contains(&ext.as_str()) {
        return Err(ShareError::UnsafeFileType);
    }
    let m = mime.to_ascii_lowercase();
    if m.contains("html")
        || m.contains("svg")
        || m.contains("javascript")
        || m.contains("ecmascript")
        || m == "application/x-msdownload"
        || m == "application/x-sh"
    {
        return Err(ShareError::UnsafeFileType);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_unambiguous_code() {
        let code = encode_code(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
        assert_eq!(code.len(), CODE_LEN);
        assert!(valid_code(&code));
        assert!(!code.contains(['0', 'O', '1', 'l', 'I']));
    }

    #[test]
    fn validates_target_and_pin() {
        assert_eq!(
            validate_config(
                TargetKind::Project,
                AuthMode::None,
                ShareScope::Deliver,
                None
            ),
            Err(ShareError::InvalidScopeForTarget)
        );
        assert_eq!(
            validate_config(
                TargetKind::WorkItem,
                AuthMode::Pin,
                ShareScope::Deliver,
                Some("12")
            ),
            Err(ShareError::InvalidPin)
        );
        assert_eq!(
            validate_config(
                TargetKind::WorkItem,
                AuthMode::Pin,
                ShareScope::Deliver,
                Some("8842")
            ),
            Ok(())
        );
        assert_eq!(
            validate_config(TargetKind::Project, AuthMode::Login, ShareScope::Read, None),
            Ok(())
        );
    }

    #[test]
    fn access_lifecycle_and_auth_modes() {
        assert_eq!(
            check_access(true, false, true, AuthMode::None, false, false),
            Err(ShareError::Revoked)
        );
        assert_eq!(
            check_access(false, true, true, AuthMode::None, false, false),
            Err(ShareError::Expired)
        );
        assert_eq!(
            check_access(false, false, false, AuthMode::None, false, false),
            Err(ShareError::CreatorInactive)
        );
        assert_eq!(
            check_access(false, false, true, AuthMode::None, false, false),
            Ok(AccessDecision::Allow)
        );
        assert_eq!(
            check_access(false, false, true, AuthMode::Pin, false, false),
            Ok(AccessDecision::NeedPin)
        );
        assert_eq!(
            check_access(false, false, true, AuthMode::Pin, false, true),
            Ok(AccessDecision::Allow)
        );
        assert_eq!(
            check_access(false, false, true, AuthMode::Login, false, false),
            Ok(AccessDecision::NeedLogin)
        );
        assert_eq!(
            check_access(false, false, true, AuthMode::Login, true, false),
            Ok(AccessDecision::Allow)
        );
    }

    #[test]
    fn write_actions_downgrade_when_closed() {
        assert_eq!(
            check_action(ShareScope::Read, ShareAction::View, false),
            Ok(())
        );
        assert_eq!(
            check_action(ShareScope::Read, ShareAction::Deliver, true),
            Err(ShareError::ActionNotAllowed)
        );
        assert_eq!(
            check_action(ShareScope::Deliver, ShareAction::Deliver, false),
            Err(ShareError::TargetClosed)
        );
        assert_eq!(
            check_action(ShareScope::Deliver, ShareAction::Deliver, true),
            Ok(())
        );
        assert_eq!(
            check_action(ShareScope::Accept, ShareAction::Accept, true),
            Ok(())
        );
        assert_eq!(
            check_action(ShareScope::Accept, ShareAction::Deliver, true),
            Err(ShareError::ActionNotAllowed)
        );
    }

    #[test]
    fn upload_quota_and_file_safety() {
        assert_eq!(check_upload_quota(19, 100, 1, 50, 20, 200), Ok(()));
        assert_eq!(
            check_upload_quota(20, 100, 1, 50, 20, 200),
            Err(ShareError::QuotaExceeded)
        );
        assert_eq!(
            check_upload_quota(1, 180, 1, 30, 20, 200),
            Err(ShareError::QuotaExceeded)
        );
        assert_eq!(check_external_file("design.png", "image/png"), Ok(()));
        assert_eq!(check_external_file("spec.pdf", "application/pdf"), Ok(()));
        assert_eq!(
            check_external_file("evil.svg", "image/svg+xml"),
            Err(ShareError::UnsafeFileType)
        );
        assert_eq!(
            check_external_file("page.html", "text/plain"),
            Err(ShareError::UnsafeFileType)
        );
        assert_eq!(
            check_external_file("ok.txt", "text/html"),
            Err(ShareError::UnsafeFileType)
        );
    }
}
