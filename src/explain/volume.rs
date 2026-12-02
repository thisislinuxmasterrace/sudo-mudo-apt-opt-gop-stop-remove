//! the linux trim facts of a volume and the quoting of printed commands.

/// what the linux discard facts say about trim, in order of precedence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) enum Trim {
    /// the whole device stack was read and no queue accepts discard.
    Refused,
    /// the mount discards freed blocks as they are released.
    Online,
    /// a layer could not be read, or a layer does not pass discard.
    MayFail,
    /// every observed queue accepts discard.
    Plain,
}

/// precedence: a complete stack that refuses discard everywhere, then an online discard mount
/// option, then any gap or refusing layer, then a stack that accepts discard. `nodiscard` is not on.
#[cfg(target_os = "linux")]
pub(crate) fn trim_of(discard: &crate::storage::facts::DiscardFacts) -> Trim {
    use crate::storage::facts::{Evidence, MountDiscard};
    let limits: Option<Vec<u64>> = discard
        .stack
        .as_ref()
        .filter(|stack| stack.complete)
        .and_then(|stack| {
            stack
                .queues
                .iter()
                .map(|(_, limit)| match limit {
                    Evidence::Reported { value, .. } => Some(*value),
                    Evidence::Unknown => None,
                })
                .collect()
        });
    let limits = limits.filter(|limits| !limits.is_empty());
    if limits
        .as_ref()
        .is_some_and(|limits| limits.iter().all(|&limit| limit == 0))
    {
        return Trim::Refused;
    }
    if matches!(
        discard.mount_option,
        Evidence::Reported {
            value: MountDiscard::Enabled | MountDiscard::Sync | MountDiscard::Async,
            ..
        }
    ) {
        return Trim::Online;
    }
    match limits {
        Some(limits) if limits.iter().all(|&limit| limit > 0) => Trim::Plain,
        _ => Trim::MayFail,
    }
}

/// a word for a printed shell command: quoted with single quotes unless it is plain.
pub(crate) fn shell_word(text: &str) -> String {
    let plain = !text.is_empty()
        && text.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(byte, b'/' | b'.' | b'_' | b'+' | b':' | b'@' | b'%' | b'-')
        });
    if plain {
        text.to_owned()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn trim_follows_the_discard_precedence() {
        use crate::device::linux::topology::DeviceNumber;
        use crate::storage::facts::{DiscardFacts, DiscardStack, Evidence, MountDiscard};

        let queue = |minor, limit: Option<u64>| {
            (
                DeviceNumber { major: 8, minor },
                limit.map_or(Evidence::Unknown, |value| Evidence::Reported {
                    value,
                    source: crate::storage::facts::Source::LinuxDiscardQueue,
                }),
            )
        };
        let option = |value| Evidence::Reported {
            value,
            source: crate::storage::facts::Source::MountInfoDiscard,
        };
        let facts = |mount_option, queues: Option<(Vec<_>, bool)>| DiscardFacts {
            mount_option,
            stack: queues.map(|(queues, complete)| DiscardStack { queues, complete }),
        };
        let zero = Some((vec![queue(0, Some(0)), queue(1, Some(0))], true));
        let accepts = Some((vec![queue(0, Some(4096))], true));
        // a complete stack that refuses discard beats an enabled option.
        assert_eq!(
            trim_of(&facts(option(MountDiscard::Enabled), zero.clone())),
            Trim::Refused
        );
        for enabled in [
            MountDiscard::Enabled,
            MountDiscard::Sync,
            MountDiscard::Async,
        ] {
            assert_eq!(trim_of(&facts(option(enabled), None)), Trim::Online);
            assert_eq!(
                trim_of(&facts(option(enabled), accepts.clone())),
                Trim::Online
            );
        }
        // nodiscard is not on.
        assert_eq!(
            trim_of(&facts(option(MountDiscard::Disabled), accepts.clone())),
            Trim::Plain
        );
        assert_eq!(trim_of(&facts(Evidence::Unknown, accepts)), Trim::Plain);
        for gap in [
            None,
            Some((vec![queue(0, Some(4096))], false)),
            Some((vec![queue(0, Some(4096)), queue(1, None)], true)),
            Some((vec![queue(0, Some(4096)), queue(1, Some(0))], true)),
            Some((Vec::new(), true)),
        ] {
            assert_eq!(
                trim_of(&facts(Evidence::Unknown, gap.clone())),
                Trim::MayFail,
                "{gap:?}"
            );
        }
        assert_eq!(
            trim_of(&facts(option(MountDiscard::Disabled), zero)),
            Trim::Refused
        );
    }

    #[test]
    fn shell_words_are_quoted_only_when_needed() {
        assert_eq!(shell_word("/System/Volumes/Data"), "/System/Volumes/Data");
        assert_eq!(shell_word("/a-b_c.d+e:f@g%h"), "/a-b_c.d+e:f@g%h");
        assert_eq!(shell_word("/Volumes/My Disk"), "'/Volumes/My Disk'");
        assert_eq!(shell_word("/Volumes/it's"), r"'/Volumes/it'\''s'");
        assert_eq!(shell_word(""), "''");
    }
}
