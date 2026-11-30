//! Large chats mirrored from another app (the Claude app, the Claude Code CLI). A send from
//! Legate starts a run that re-reads the whole conversation, which for a long chat costs as
//! much as many ordinary turns. Settings, General, "Large chats from other apps" picks whether
//! the Lead chat asks before the first send or keeps such chats read-only.

use legate_core::{LARGE_CHAT_TOKENS, LargeChats};

/// What the Lead chat lets a send do in the open chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    /// Send as usual: not a large mirrored chat, or the person already said yes.
    Open,
    /// Ask once before sending.
    Confirm,
    /// No sending from Legate.
    ReadOnly,
}

/// `tokens`: the size of the open chat when it is mirrored from another app (`None` for
/// Legate's own). `confirmed`: the person already agreed to send in this chat.
pub fn gate(tokens: Option<u64>, setting: LargeChats, confirmed: bool) -> Gate {
    if !tokens.is_some_and(|tokens| tokens >= LARGE_CHAT_TOKENS) {
        return Gate::Open;
    }
    match setting {
        LargeChats::Readonly => Gate::ReadOnly,
        LargeChats::Ask if confirmed => Gate::Open,
        LargeChats::Ask => Gate::Confirm,
    }
}

/// "545K tokens", "1.2M tokens".
pub fn tokens_phrase(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        let millions = tokens as f64 / 1_000_000.0;
        format!("{} tokens", trim_point(format!("{millions:.1}")) + "M")
    } else if tokens >= 1_000 {
        format!("{}K tokens", (tokens + 500) / 1_000)
    } else {
        format!("{tokens} tokens")
    }
}

fn trim_point(text: String) -> String {
    text.strip_suffix(".0").map(str::to_string).unwrap_or(text)
}

#[cfg(test)]
mod tests {
    use super::{Gate, gate, tokens_phrase};
    use legate_core::LargeChats;

    #[test]
    fn only_large_mirrored_chats_are_held_back() {
        assert_eq!(
            gate(None, LargeChats::Readonly, false),
            Gate::Open,
            "Legate's own chat"
        );
        assert_eq!(
            gate(Some(40_000), LargeChats::Readonly, false),
            Gate::Open,
            "small"
        );
        assert_eq!(gate(Some(545_000), LargeChats::Ask, false), Gate::Confirm);
        assert_eq!(
            gate(Some(545_000), LargeChats::Ask, true),
            Gate::Open,
            "said yes"
        );
        assert_eq!(
            gate(Some(545_000), LargeChats::Readonly, true),
            Gate::ReadOnly
        );
    }

    #[test]
    fn sizes_read_short() {
        assert_eq!(tokens_phrase(545_002), "545K tokens");
        assert_eq!(tokens_phrase(100_000), "100K tokens");
        assert_eq!(tokens_phrase(1_200_000), "1.2M tokens");
        assert_eq!(tokens_phrase(2_000_000), "2M tokens");
        assert_eq!(tokens_phrase(950), "950 tokens");
    }
}
