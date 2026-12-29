//! the one powershell process that reads the shadow copies and the bitlocker state of the target
//! volumes, and the parse of what it prints. the parse has no windows calls, so it is tested on
//! captured text everywhere.

use super::Protection;

/// the volume guid paths, joined by `;`, reach the script through the environment, never through
/// its text.
pub(super) const VOLUMES_ENV: &str = "MUDO_FACTS_VOLUMES";

/// reads only locale-independent cim properties. the shadow copies are counted inside the script
/// and only for the volumes asked about, so the output grows with the targets, never with the
/// machine's shadow copies, and stays under the advisory cap. each part reports its own failure, so
/// a missing bitlocker provider (windows home) still leaves the shadow copies counted, and the
/// other way round. a shadow copy whose volume name is not a volume guid path fails the count. the
/// progress records of module loading and cim calls are turned off, so they never draw on the
/// console.
pub(super) const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$volumes = @($env:MUDO_FACTS_VOLUMES.Split(';'))
try {
    $counts = @{}
    foreach ($volume in $volumes) { $counts[$volume] = 0 }
    foreach ($copy in @(Get-CimInstance -Namespace 'root/cimv2' -ClassName Win32_ShadowCopy)) {
        $name = ([string]$copy.VolumeName).TrimEnd('\')
        if ($name -notmatch '^\\\\\?\\Volume\{[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}\}$') {
            throw 'a shadow copy names no volume'
        }
        if ($counts.ContainsKey($name)) { $counts[$name] += 1 }
    }
    foreach ($volume in $volumes) {
        [Console]::WriteLine('shadows ' + $volume + ' ' + $counts[$volume].ToString([Globalization.CultureInfo]::InvariantCulture))
    }
    [Console]::WriteLine('shadows listed')
} catch {
    [Console]::WriteLine('shadows failed')
}
try {
    $encryptable = @(Get-CimInstance -Namespace 'root/cimv2/Security/MicrosoftVolumeEncryption' -ClassName Win32_EncryptableVolume)
} catch {
    $encryptable = $null
}
foreach ($volume in $volumes) {
    $state = 'unknown'
    if ($null -ne $encryptable) {
        try {
            $found = @($encryptable | Where-Object { $_.DeviceID -and $_.DeviceID.TrimEnd('\') -ieq $volume })
            if ($found.Count -eq 1) {
                $status = Invoke-CimMethod -InputObject $found[0] -MethodName GetProtectionStatus
                $conversion = Invoke-CimMethod -InputObject $found[0] -MethodName GetConversionStatus -Arguments @{ PrecisionFactor = [uint32]0 }
                if ($status.ReturnValue -eq 0 -and $null -ne $status.ProtectionStatus -and
                    $conversion.ReturnValue -eq 0 -and $null -ne $conversion.ConversionStatus -and
                    $null -ne $conversion.EncryptionFlags -and $null -ne $conversion.WipingStatus) {
                    $state = (@($status.ProtectionStatus, $conversion.ConversionStatus,
                        $conversion.EncryptionFlags, $conversion.WipingStatus) |
                        ForEach-Object { $_.ToString([Globalization.CultureInfo]::InvariantCulture) }) -join ' '
                }
            }
        } catch {
            $state = 'unknown'
        }
    }
    [Console]::WriteLine('bitlocker ' + $volume + ' ' + $state)
}
"#;

/// what the query said about one volume; `None` where it gave no answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Answer {
    pub(super) shadow_copies: Option<usize>,
    pub(super) protection: Option<Protection>,
}

/// one answer per volume of `volumes`, in their order. a shadow-copy count counts only when the
/// listing ended with `shadows listed` and did not fail.
pub(super) fn parse(volumes: &[String], bytes: &[u8]) -> Vec<Answer> {
    let mut answers = vec![Answer::default(); volumes.len()];
    let Ok(text) = std::str::from_utf8(bytes) else {
        return answers;
    };
    let guids: Vec<Option<&str>> = volumes
        .iter()
        .map(|volume| volume_guid_text(volume))
        .collect();
    let (mut listed, mut failed) = (false, false);
    let mut shadows = vec![None; volumes.len()];
    let mut protection = vec![None; volumes.len()];
    for line in text.lines() {
        if line == "shadows listed" {
            listed = true;
        } else if line == "shadows failed" {
            failed = true;
        } else if let Some((volume, count)) = per_volume(line, "shadows ") {
            let count = (!count.is_empty() && count.bytes().all(|byte| byte.is_ascii_digit()))
                .then(|| count.parse().ok())
                .flatten();
            record(&guids, volume, count, &mut shadows);
        } else if let Some(row) = line.strip_prefix("bitlocker ") {
            // even an unknown or missing state must count against another row for this volume.
            let (volume, state) = row.split_once(' ').unwrap_or((row, ""));
            record(&guids, volume, bitlocker_state(state), &mut protection);
        }
    }
    let counted = listed && !failed;
    for (index, answer) in answers.iter_mut().enumerate() {
        answer.shadow_copies = shadows[index].flatten().filter(|_| counted);
        answer.protection = protection[index].flatten();
    }
    answers
}

/// `GetProtectionStatus` 0 is off, 1 on; `GetConversionStatus` 0 is fully decrypted, 1 fully
/// encrypted, 2 to 5 encrypting, decrypting or paused in either; encryption flag 1 is data-only
/// (used space only) encryption, and wiping status 1 says the free space was wiped since.
fn bitlocker_state(state: &str) -> Option<Protection> {
    let mut fields = state.split(' ');
    let mut number = || {
        let field = fields.next()?;
        if !field.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        field.parse::<u32>().ok()
    };
    let (protection, conversion, flags, wiping) = (number()?, number()?, number()?, number()?);
    if fields.next().is_some() {
        return None;
    }
    match (protection, conversion) {
        (0, 0) => Some(Protection::Disabled),
        (0 | 1, 2..=5) => Some(Protection::Converting),
        (0, 1) => Some(Protection::Suspended),
        (1, 1) if flags & 1 != 0 && wiping != 1 => Some(Protection::UsedSpaceOnly),
        (1, 1) => Some(Protection::Enabled),
        _ => None,
    }
}

/// the volume and the value of a `<prefix><volume> <value>` line.
fn per_volume<'a>(line: &'a str, prefix: &str) -> Option<(&'a str, &'a str)> {
    line.strip_prefix(prefix)?.rsplit_once(' ')
}

/// stores `value` for each asked volume that `volume` names. a volume reported twice with
/// different values is not known; a line for a volume that was not asked about changes nothing.
fn record<T: Copy + PartialEq>(
    guids: &[Option<&str>],
    volume: &str,
    value: Option<T>,
    seen: &mut [Option<Option<T>>],
) {
    let Some(guid) = volume_guid_text(volume) else {
        return;
    };
    for (index, wanted) in guids.iter().enumerate() {
        if wanted.is_some_and(|wanted| wanted.eq_ignore_ascii_case(guid)) {
            seen[index] = match seen[index] {
                None => Some(value),
                Some(before) if before == value => Some(value),
                Some(_) => Some(None),
            };
        }
    }
}

/// the guid inside `\\?\Volume{<guid>}`, checked for its 36 characters.
pub(super) fn volume_guid_text(raw: &str) -> Option<&str> {
    let raw = raw.strip_prefix(r"\\?\")?.strip_suffix('}')?;
    let (kind, guid) = raw.split_once('{')?;
    if !kind.eq_ignore_ascii_case("volume")
        || guid.len() != 36
        || !guid.bytes().enumerate().all(|(i, byte)| match i {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
    {
        return None;
    }
    Some(guid)
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: &str = r"\\?\Volume{12345678-abcd-1234-1234-123456789abc}";
    const D: &str = r"\\?\Volume{87654321-abcd-1234-1234-123456789abc}";

    fn volumes() -> Vec<String> {
        vec![C.to_owned(), D.to_owned()]
    }

    #[test]
    fn one_query_counts_each_volume_and_names_its_bitlocker_state() {
        let text = format!(
            "shadows {C} 2\r\nshadows {D} 0\r\nshadows listed\r\nbitlocker {C} 1 1 0 0\r\nbitlocker {D} 0 0 0 0\r\n"
        );
        assert_eq!(
            parse(&volumes(), text.as_bytes()),
            [
                Answer {
                    shadow_copies: Some(2),
                    protection: Some(Protection::Enabled),
                },
                Answer {
                    shadow_copies: Some(0),
                    protection: Some(Protection::Disabled),
                },
            ]
        );
        // the volume is matched by its guid in any case.
        let upper = format!("shadows {} 3\nshadows listed\n", C.to_ascii_uppercase());
        assert_eq!(
            parse(&volumes(), upper.as_bytes())[0].shadow_copies,
            Some(3)
        );
    }

    #[test]
    fn each_part_fails_on_its_own() {
        // windows home has no bitlocker provider: the shadow copies are still counted.
        let text = format!("shadows {C} 1\nshadows {D} 0\nshadows listed\nbitlocker {C} unknown\n");
        assert_eq!(
            parse(&volumes(), text.as_bytes()),
            [
                Answer {
                    shadow_copies: Some(1),
                    protection: None,
                },
                Answer {
                    shadow_copies: Some(0),
                    protection: None,
                },
            ]
        );
        // a failed or unfinished listing counts nothing, bitlocker stays known.
        for listing in [
            "shadows failed\n".to_owned(),
            format!("shadows {C} 1\n"),
            format!("shadows {C} 1\nshadows listed\nshadows failed\n"),
        ] {
            let text = format!("{listing}bitlocker {D} 1 1 0 0\n");
            assert_eq!(
                parse(&volumes(), text.as_bytes()),
                [
                    Answer::default(),
                    Answer {
                        shadow_copies: None,
                        protection: Some(Protection::Enabled),
                    },
                ]
            );
        }
        assert_eq!(parse(&volumes(), b"\xff\xfe"), [Answer::default(); 2]);
        assert_eq!(parse(&volumes(), b""), [Answer::default(); 2]);
    }

    #[test]
    fn a_volume_without_its_own_count_is_not_known() {
        // listed, but no line for d: its count is not assumed to be zero.
        let text = format!("shadows {C} 1\nshadows listed\n");
        let answers = parse(&volumes(), text.as_bytes());
        assert_eq!(answers[0].shadow_copies, Some(1));
        assert_eq!(answers[1].shadow_copies, None);
        for count in ["", "x", "-1", "+1", " 1", "1.0", "99999999999999999999999"] {
            let text = format!("shadows {C} {count}\nshadows listed\n");
            assert_eq!(
                parse(&volumes(), text.as_bytes())[0].shadow_copies,
                None,
                "{count:?}"
            );
        }
        let conflict = format!("shadows {C} 1\nshadows {C} 2\nshadows listed\n");
        assert_eq!(
            parse(&volumes(), conflict.as_bytes())[0].shadow_copies,
            None
        );
    }

    #[test]
    fn bitlocker_protection_and_conversion_name_the_state() {
        for (state, expected) in [
            ("0 0 0 0", Some(Protection::Disabled)),
            ("1 1 0 0", Some(Protection::Enabled)),
            // data-only encryption whose free space was wiped since leaves no plain free blocks.
            ("1 1 1 1", Some(Protection::Enabled)),
            ("1 1 1 0", Some(Protection::UsedSpaceOnly)),
            ("1 1 65537 2", Some(Protection::UsedSpaceOnly)),
            ("0 1 0 0", Some(Protection::Suspended)),
            ("0 1 1 0", Some(Protection::Suspended)),
            ("1 2 0 0", Some(Protection::Converting)),
            ("0 3 0 0", Some(Protection::Converting)),
            ("1 4 1 0", Some(Protection::Converting)),
            ("0 5 0 0", Some(Protection::Converting)),
            // a locked volume, a state that is not defined, or a decrypted volume that says it
            // is protected, is not known.
            ("2 1 0 0", None),
            ("1 6 0 0", None),
            ("1 0 0 0", None),
        ] {
            let text = format!("bitlocker {C} {state}\n");
            assert_eq!(
                parse(&volumes(), text.as_bytes())[0].protection,
                expected,
                "{state}"
            );
        }
    }

    #[test]
    fn bitlocker_lines_that_are_not_four_numbers_or_in_conflict_are_unknown() {
        for state in [
            "unknown",
            "",
            "1",
            "1 1 0",
            "1 1 0 x",
            "1 1 0 -1",
            "1 1 0 +0",
            " 1 1 0 0",
            "1 1 0 99999999999",
        ] {
            let text = format!("bitlocker {C} {state}\n");
            assert_eq!(
                parse(&volumes(), text.as_bytes())[0].protection,
                None,
                "{state:?}"
            );
        }
        let conflict = format!("bitlocker {C} 1 1 0 0\nbitlocker {C} 0 0 0 0\n");
        assert_eq!(parse(&volumes(), conflict.as_bytes())[0].protection, None);
        let repeated = format!("bitlocker {C} 1 1 0 0\nbitlocker {C} 1 1 0 0\n");
        assert_eq!(
            parse(&volumes(), repeated.as_bytes())[0].protection,
            Some(Protection::Enabled)
        );
        // a line for a volume that was not asked about changes nothing.
        let other = r"\\?\Volume{00000000-0000-0000-0000-000000000000}";
        let text = format!("bitlocker {other} 1 1 0 0\nshadows {other} 4\nshadows listed\n");
        assert_eq!(parse(&volumes(), text.as_bytes()), [Answer::default(); 2]);
    }

    #[test]
    fn a_bad_bitlocker_row_invalidates_only_its_volume_in_either_order() {
        let valid = format!("bitlocker {C} 1 1 0 0");
        for suffix in [
            " unknown",
            "",
            " 1 1 0",
            " 1 1 0 x",
            " 1 1 0 0 0",
            "  1 1 0 0",
        ] {
            let bad = format!("bitlocker {}{suffix}", C.to_ascii_uppercase());
            for (first, second) in [(&valid, &bad), (&bad, &valid)] {
                let text = format!(
                    "shadows {C} 2\nshadows listed\n{first}\nbitlocker {D} 0 0 0 0\n{second}\n"
                );
                let answers = parse(&volumes(), text.as_bytes());
                assert_eq!(answers[0].protection, None, "{text}");
                assert_eq!(answers[0].shadow_copies, Some(2));
                assert_eq!(answers[1].protection, Some(Protection::Disabled));
            }
        }
    }

    #[test]
    fn volume_guids_need_the_full_form() {
        assert_eq!(
            volume_guid_text(C),
            Some("12345678-abcd-1234-1234-123456789abc")
        );
        for raw in [
            "",
            "C:",
            r"\\?\Volume{12345678-abcd-1234-1234-123456789ab}",
            r"\\?\Disk{12345678-abcd-1234-1234-123456789abc}",
            r"\\?\Volume{12345678xabcd-1234-1234-123456789abc}",
        ] {
            assert_eq!(volume_guid_text(raw), None);
        }
    }

    #[test]
    fn the_script_counts_only_the_volumes_from_the_environment() {
        assert!(SCRIPT.contains(&format!("$env:{VOLUMES_ENV}")));
        for marker in [
            "$ProgressPreference = 'SilentlyContinue'",
            "$counts = @{}",
            "'shadows '",
            "'shadows listed'",
            "'shadows failed'",
            "'bitlocker '",
        ] {
            assert!(SCRIPT.contains(marker), "{marker}");
        }
        // no row per shadow copy: the output size depends only on the volumes asked about.
        assert!(!SCRIPT.contains("'shadow '"));
    }
}
