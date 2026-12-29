//! `facts.key` of a target: the fscrypt folder and the container whose keys protect it, or `null`
//! when none was found. finding none is not proof that no key protects the target.

use crate::assessment::key::{Container, FscryptFolder, KeyFacts};
use crate::json;

pub(super) fn push(out: &mut String, key: &KeyFacts) {
    if key.is_empty() {
        out.push_str("null");
        return;
    }
    out.push_str("{\"fscrypt\":");
    match &key.fscrypt {
        Some(folder) => push_fscrypt(out, folder),
        None => out.push_str("null"),
    }
    out.push_str(",\"container\":");
    match &key.container {
        Some(container) => push_container(out, container),
        None => out.push_str("null"),
    }
    out.push('}');
}

fn push_fscrypt(out: &mut String, folder: &FscryptFolder) {
    out.push('{');
    json::push_named_path(out, "folder", &folder.folder);
    out.push_str(",\"key\":");
    json::push_str(out, folder.key.code());
    out.push('}');
}

fn push_container(out: &mut String, container: &Container) {
    out.push_str("{\"kind\":");
    json::push_str(out, container.kind.code());
    out.push(',');
    push_optional_path(out, "path", container.path.as_deref());
    out.push_str(",\"mapping\":");
    match &container.mapping {
        Some(mapping) => json::push_str(out, mapping),
        None => out.push_str("null"),
    }
    out.push(',');
    push_optional_path(out, "mount", container.mount.as_deref());
    out.push_str(",\"key\":");
    json::push_str(out, container.key.code());
    out.push_str(",\"confidence\":");
    json::push_str(out, container.kind.confidence());
    out.push_str(",\"place\":{");
    let place = &container.place;
    push_optional_path(out, "sync", place.sync.as_deref());
    out.push_str(",\"snapshots\":");
    match &place.snapshots {
        Some(snapshots) => {
            out.push_str("{\"tool\":");
            json::push_str(out, snapshots.tool);
            out.push_str(",\"scope\":");
            json::push_str(out, snapshots.scope);
            out.push(',');
            json::push_u64_field(out, "count", snapshots.count as u64);
            out.push('}');
        }
        None => out.push_str("null"),
    }
    out.push_str(",\"could_not_check\":[");
    if let Some(item) = place.could_not_check {
        json::push_str(out, item.code());
    }
    out.push_str("]}}");
}

fn push_optional_path(out: &mut String, key: &str, path: Option<&std::path::Path>) {
    match path {
        Some(path) => json::push_named_path(out, key, path),
        None => {
            out.push('"');
            out.push_str(key);
            out.push_str("\":null");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::assessment::key::{ContainerKind, KeyState, Place, PlaceSnapshots};

    fn written(key: &KeyFacts) -> String {
        let mut out = String::new();
        push(&mut out, key);
        out
    }

    #[test]
    fn no_key_is_null_and_a_container_writes_every_field() {
        assert_eq!(written(&KeyFacts::default()), "null");
        let key = KeyFacts {
            fscrypt: Some(FscryptFolder {
                folder: PathBuf::from("/home/ann/private"),
                key: KeyState::Absent,
            }),
            container: Some(Container {
                kind: ContainerKind::Luks { version: Some(2) },
                path: Some(PathBuf::from("/home/ann/vault.img")),
                mapping: Some("/dev/mapper/vault".to_owned()),
                mount: Some(PathBuf::from("/home/ann/vault-mnt")),
                key: KeyState::Present,
                place: Place {
                    sync: None,
                    snapshots: Some(PlaceSnapshots {
                        tool: "btrfs",
                        scope: "subvolume",
                        count: 2,
                    }),
                    could_not_check: None,
                },
            }),
        };
        assert_eq!(
            written(&key),
            concat!(
                "{\"fscrypt\":{\"folder\":\"/home/ann/private\",\"key\":\"absent\"},",
                "\"container\":{\"kind\":\"luks\",\"path\":\"/home/ann/vault.img\",",
                "\"mapping\":\"/dev/mapper/vault\",\"mount\":\"/home/ann/vault-mnt\",",
                "\"key\":\"present\",\"confidence\":\"high\",\"place\":{\"sync\":null,",
                "\"snapshots\":{\"tool\":\"btrfs\",\"scope\":\"subvolume\",\"count\":2},",
                "\"could_not_check\":[]}}}"
            )
        );
        let value: serde_json::Value = serde_json::from_str(&written(&key)).unwrap();
        assert!(value.is_object());
    }

    #[test]
    fn a_virtual_disk_has_no_path_and_medium_confidence() {
        let key = KeyFacts {
            fscrypt: None,
            container: Some(Container {
                kind: ContainerKind::BitlockerVhdx {
                    used_space_only: false,
                },
                path: None,
                mapping: None,
                mount: None,
                key: KeyState::Present,
                place: Place {
                    could_not_check: Some(
                        crate::assessment::not_checked::CouldNotCheck::ShadowCopies,
                    ),
                    ..Place::default()
                },
            }),
        };
        assert_eq!(
            written(&key),
            concat!(
                "{\"fscrypt\":null,\"container\":{\"kind\":\"bitlocker_vhdx\",\"path\":null,",
                "\"mapping\":null,\"mount\":null,\"key\":\"present\",\"confidence\":\"medium\",",
                "\"place\":{\"sync\":null,\"snapshots\":null,\"could_not_check\":[\"shadow_copies\"]}}}"
            )
        );
    }
}
