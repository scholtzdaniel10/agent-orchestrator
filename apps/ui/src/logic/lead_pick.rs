//! Which Lead a project has, and when the window should ask for one.

use legate_core::ProviderId;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LeadPick {
    /// Not read from the settings yet.
    #[default]
    Loading,
    /// Nobody has picked for this project.
    Unset,
    /// Picked; `None` is Auto.
    Picked(Option<ProviderId>),
}

impl LeadPick {
    /// From the backend's answer: "auto", a plan's id, or nothing.
    pub fn from_answer(answer: Option<&str>) -> Self {
        match answer {
            None => Self::Unset,
            Some(id) => Self::Picked(ProviderId::parse(id)),
        }
    }

    /// Ask once per project, and only while nothing is open in the middle.
    pub fn asks(self, stage_empty: bool) -> bool {
        self == Self::Unset && stage_empty
    }
}

#[cfg(test)]
mod tests {
    use super::LeadPick;
    use legate_core::ProviderId;

    #[test]
    fn it_asks_once_and_never_over_work_in_progress() {
        let unset = LeadPick::from_answer(None);
        assert!(unset.asks(true));
        assert!(!unset.asks(false));
        assert!(!LeadPick::Loading.asks(true));
        assert!(!LeadPick::from_answer(Some("auto")).asks(true));
        assert_eq!(
            LeadPick::from_answer(Some("claude")),
            LeadPick::Picked(Some(ProviderId::Claude))
        );
    }
}
