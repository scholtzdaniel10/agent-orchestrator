//! The `/` picker in the Lead composer: the commands and skills the Lead's CLI lists.

/// The most names the picker shows at once.
pub const MAX_SHOWN: usize = 8;

/// The commands for a draft that is only `/` and a word so far; empty otherwise. Names that
/// start with the word come first (also after a plugin's `name:`), then names that contain it.
pub fn matches<'a>(draft: &str, commands: &'a [String]) -> Vec<&'a str> {
    let Some(word) = draft.strip_prefix('/') else {
        return Vec::new();
    };
    if word.chars().any(char::is_whitespace) {
        return Vec::new();
    }
    let word = word.to_lowercase();
    let starts = |name: &str| {
        let name = name.to_lowercase();
        name.starts_with(&word)
            || name
                .rsplit_once(':')
                .is_some_and(|(_, own)| own.starts_with(&word))
    };
    let mut shown: Vec<&str> = commands
        .iter()
        .map(String::as_str)
        .filter(|name| starts(name))
        .collect();
    shown.extend(
        commands
            .iter()
            .map(String::as_str)
            .filter(|name| !starts(name) && name.to_lowercase().contains(&word)),
    );
    shown.truncate(MAX_SHOWN);
    shown
}

/// The draft after picking `name`: the command, then a space for its arguments.
pub fn pick(name: &str) -> String {
    format!("/{name} ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn a_slash_word_lists_names_that_start_with_it_before_names_that_contain_it() {
        let commands = names(&[
            "review",
            "superpowers:brainstorming",
            "security-review",
            "superpowers:requesting-code-review",
        ]);
        assert_eq!(
            matches("/rev", &commands),
            vec![
                "review",
                "security-review",
                "superpowers:requesting-code-review"
            ]
        );
        assert_eq!(
            matches("/Brain", &commands),
            vec!["superpowers:brainstorming"]
        );
        assert_eq!(matches("/", &commands).len(), 4);
    }

    #[test]
    fn the_picker_closes_once_the_command_has_arguments_or_without_a_slash() {
        let commands = names(&["review"]);
        assert!(matches("/review the router", &commands).is_empty());
        assert!(matches("review", &commands).is_empty());
        assert!(matches("", &commands).is_empty());
        assert!(matches("/zzz", &commands).is_empty());
    }

    #[test]
    fn at_most_eight_names_show_and_picking_one_leaves_room_for_arguments() {
        let commands = (0..20).map(|n| format!("c{n}")).collect::<Vec<_>>();
        assert_eq!(matches("/c", &commands).len(), MAX_SHOWN);
        assert_eq!(pick("review"), "/review ");
    }
}
