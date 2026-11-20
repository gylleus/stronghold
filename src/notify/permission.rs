//! The warning survives ordinary frames and failed probes; only permission recovery resets it.

#[derive(Default)]
pub struct DeniedWarning {
    denied: bool,
    dismissed: bool,
}

impl DeniedWarning {
    /// `None` means no reliable answer, not permission recovery.
    pub fn observe(&mut self, allowed: Option<bool>) {
        match allowed {
            Some(true) => {
                self.denied = false;
                self.dismissed = false;
            }
            Some(false) => self.denied = true,
            None => {}
        }
    }

    pub fn visible(&self) -> bool {
        self.denied && !self.dismissed
    }

    pub fn dismiss(&mut self) {
        self.dismissed = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn denial_stays_until_dismissed_or_allowed_and_can_recur() {
        let mut warning = DeniedWarning::default();
        assert!(!warning.visible());
        warning.observe(Some(false));
        assert!(warning.visible());
        warning.observe(None);
        assert!(warning.visible());
        warning.dismiss();
        warning.observe(Some(false));
        assert!(!warning.visible());
        warning.observe(Some(true));
        assert!(!warning.visible());
        warning.observe(Some(false));
        assert!(warning.visible());
    }
}
