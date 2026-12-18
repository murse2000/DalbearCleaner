//! Update notices and update-related App actions.

use super::engine::spawn_install_update;
use super::window::confirm;
use super::*;

/// Which kind of notification balloon was shown most recently.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BalloonKind {
    #[default]
    Other,
    UpdateAvailable,
}

/// Only an update-availability balloon should open the install confirmation.
pub fn balloon_click_installs(kind: BalloonKind, state: &UpdateState) -> bool {
    kind == BalloonKind::UpdateAvailable && matches!(state, UpdateState::Available(_))
}

/// Tracks which update version was already announced via balloon so repeated
/// checks do not spam, while allowing a new balloon after an install failure.
#[derive(Default)]
pub struct UpdateNotice {
    notified: Option<Version>,
}

impl UpdateNotice {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns true when `state` is an available update that has not been
    /// announced yet, and records it as announced.
    pub fn should_announce(&mut self, state: &UpdateState) -> bool {
        match state {
            UpdateState::Available(update) => {
                if self.notified.as_ref() == Some(&update.version) {
                    false
                } else {
                    self.notified = Some(update.version.clone());
                    true
                }
            }
            _ => false,
        }
    }

    /// Forget the announced version so retrying the same version balloons again.
    pub fn on_install_failure(&mut self) {
        self.notified = None;
    }
}

impl App {
    pub(crate) fn request_update_check_manual(&mut self) {
        // The engine thread claims `update_busy` and reports `Checking` once it
        // actually starts the worker, so there is no busy-flag deadlock.
        let _ = self.shared.request_update_check();
    }

    pub(crate) fn confirm_install_update(&mut self) {
        let UpdateState::Available(update) = self.update_state.clone() else {
            return;
        };
        if self.shared.update_busy.swap(true, Ordering::SeqCst) {
            return;
        }
        let text = format!(
            "DalbearCleaner v{} 버전으로 업데이트하시겠습니까?\n\n다운로드하고 확인한 뒤 프로그램을 다시 시작합니다.",
            update.version
        );
        if !confirm(self.hwnd, &text, "DalbearCleaner 업데이트") {
            self.shared.update_busy.store(false, Ordering::SeqCst);
            return;
        }
        self.set_update_state(UpdateState::Downloading {
            version: update.version.clone(),
        });
        spawn_install_update(self.shared.clone(), update);
    }

    fn update_available_balloon(&mut self, version: &Version) {
        let text = format!("새 버전 v{version}을(를) 사용할 수 있습니다. 클릭하여 설치하세요.");
        self.last_balloon = BalloonKind::UpdateAvailable;
        self.tray
            .balloon("DalbearCleaner 업데이트", &text, NIIF_INFO);
    }

    pub(super) fn set_update_state(&mut self, state: UpdateState) {
        *self
            .shared
            .update_state
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = state.clone();
        self.update_state = state.clone();
        self.ui.update_update_state(&state);
        let cfg = self
            .shared
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        self.ui.apply_enabled(&cfg, self.cleaning);
    }

    pub(super) fn on_update_message(&mut self, kind: u32) {
        let state = self
            .shared
            .update_state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        self.update_state = state.clone();
        self.ui.update_update_state(&state);
        let cfg = self
            .shared
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        self.ui.apply_enabled(&cfg, self.cleaning);

        match kind {
            1 => {
                if let UpdateState::Available(update) = &state
                    && self.update_notice.should_announce(&state)
                {
                    let version = update.version.clone();
                    self.update_available_balloon(&version);
                }
            }
            2 => {
                if let UpdateState::Failed { message } = &state {
                    self.update_notice.on_install_failure();
                    let message = message.clone();
                    self.balloon("업데이트 실패", &message, NIIF_ERROR);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updater::AvailableUpdate;
    use semver::Version;

    fn available_update(version: &str) -> UpdateState {
        UpdateState::Available(AvailableUpdate {
            version: Version::parse(version).unwrap(),
            tag: format!("v{version}"),
            exe_url: "https://example.com/DalbearCleaner.exe".into(),
            sha256_url: "https://example.com/DalbearCleaner.exe.sha256".into(),
            exe_size: 10,
            notes: String::new(),
            html_url: String::new(),
        })
    }

    #[test]
    fn balloon_click_opens_install_only_for_update_balloon() {
        let available = available_update("0.2.0");
        assert!(!balloon_click_installs(BalloonKind::Other, &available));
        assert!(!balloon_click_installs(
            BalloonKind::UpdateAvailable,
            &UpdateState::Idle
        ));
        assert!(!balloon_click_installs(
            BalloonKind::UpdateAvailable,
            &UpdateState::Failed {
                message: "x".into()
            }
        ));
        assert!(balloon_click_installs(
            BalloonKind::UpdateAvailable,
            &available
        ));
    }

    #[test]
    fn update_notice_announces_once_and_again_after_install_failure() {
        let mut notice = UpdateNotice::new();
        let state = available_update("0.2.0");
        assert!(notice.should_announce(&state));
        assert!(!notice.should_announce(&state));
        notice.on_install_failure();
        assert!(notice.should_announce(&state));
        assert!(notice.should_announce(&available_update("0.3.0")));
        assert!(!notice.should_announce(&UpdateState::UpToDate {
            version: Version::parse("0.1.0").unwrap()
        }));
        assert!(!notice.should_announce(&UpdateState::Failed {
            message: "boom".into()
        }));
    }
}
