use super::*;
use crate::assessment::target::{Os, TargetVolume};
use crate::storage::{Encryption, Layers, Medium};

fn facts(kind: TargetKind, volume: TargetVolume) -> TargetFacts {
    TargetFacts {
        kind,
        link: None,
        volume,
    }
}

fn ext4(encryption: Encryption) -> TargetVolume {
    TargetVolume {
        filesystem: Some("ext4".to_owned()),
        mount: Some(PathBuf::from("/home/ann/vault-mnt")),
        medium: Medium::Flash,
        encryption,
        layers: Some(Layers::default()),
        ..TargetVolume::unread(Os::Linux)
    }
}

fn vault(place: Place) -> Container {
    Container {
        kind: ContainerKind::Luks { version: Some(2) },
        path: Some(PathBuf::from("/home/ann/vault.img")),
        mapping: Some("/dev/mapper/vault".to_owned()),
        mount: Some(PathBuf::from("/home/ann/vault-mnt")),
        key: KeyState::Present,
        place,
    }
}

#[test]
fn a_luks_container_prints_the_lines_of_the_design() {
    let container = vault(Place {
        snapshots: Some(PlaceSnapshots {
            tool: "btrfs",
            scope: "subvolume",
            count: 2,
        }),
        ..Place::default()
    });
    assert_eq!(
        container.line(),
        "inside the luks container /home/ann/vault.img: destroying its key makes it unreadable to anyone without a copy of the image or its header and the passphrase"
    );
    assert_eq!(
        container.detail(),
        ContainerDetail {
            fact: "luks2 container /home/ann/vault.img, open as /dev/mapper/vault, mounted at /home/ann/vault-mnt".to_owned(),
            action: Some("to make it unreadable: unmount it, close it, then destroy its key slots with cryptsetup erase <container>; check the name first".to_owned()),
            limits: "limits: any copy of vault.img opens with the passphrase; its folder has 2 btrfs snapshots. a header backup opens it too. on flash or copy-on-write storage an old header copy may remain. a hibernation image or unencrypted swap written while it was open may hold its key".to_owned(),
        }
    );
}

#[test]
fn a_container_says_what_it_could_not_name_or_count() {
    let container = Container {
        kind: ContainerKind::Luks { version: None },
        path: None,
        mapping: None,
        mount: None,
        key: KeyState::Present,
        place: Place {
            sync: Some(PathBuf::from("/home/ann/Dropbox")),
            snapshots: None,
            could_not_check: Some(CouldNotCheck::ZfsSnapshots),
        },
    };
    assert_eq!(
        container.line(),
        "inside a luks container whose file could not be named: destroying its key makes it unreadable to anyone without a copy of the image or its header and the passphrase"
    );
    let detail = container.detail();
    assert_eq!(detail.fact, "luks container (its file could not be named)");
    assert_eq!(
        detail.limits,
        "limits: any copy of the image opens with the passphrase; its folder's zfs snapshots (could not count); it is in the sync folder /home/ann/Dropbox, which may keep copies elsewhere. a header backup opens it too. on flash or copy-on-write storage an old header copy may remain. a hibernation image or unencrypted swap written while it was open may hold its key"
    );
    let one = vault(Place {
        snapshots: Some(PlaceSnapshots {
            tool: "zfs",
            scope: "dataset",
            count: 1,
        }),
        ..Place::default()
    });
    assert!(
        one.detail()
            .limits
            .contains("; its folder has 1 zfs snapshot. ")
    );
}

#[test]
fn a_bitlocker_virtual_disk_names_no_command() {
    let container = Container {
        kind: ContainerKind::BitlockerVhdx {
            used_space_only: false,
        },
        path: None,
        mapping: None,
        mount: None,
        key: KeyState::Present,
        place: Place::default(),
    };
    assert_eq!(container.kind.code(), "bitlocker_vhdx");
    assert_eq!(container.kind.confidence(), "medium");
    assert_eq!(ContainerKind::Luks { version: None }.confidence(), "high");
    assert!(container.line().contains("copies may still open"));
    let detail = container.detail();
    assert_eq!(detail.action, None);
    assert!(detail.limits.contains("its password or recovery key"));

    let partial = Container {
        kind: ContainerKind::BitlockerVhdx {
            used_space_only: true,
        },
        ..container
    };
    assert_eq!(partial.kind.code(), "bitlocker_vhdx");
    assert!(partial.line().contains("older deleted data"));
    assert!(partial.detail().fact.contains("unencrypted data"));
    assert_eq!(partial.detail().action, None);
}

#[test]
fn the_fscrypt_line_names_the_folder_and_the_key() {
    let folder = |key| FscryptFolder {
        folder: PathBuf::from("/home/ann/private"),
        key,
    };
    let file = Path::new("/home/ann/private/notes.md");
    assert_eq!(
        folder(KeyState::Present).line(file),
        "fscrypt folder /home/ann/private (key present): removing one file does not destroy its key; the whole folder shares it"
    );
    assert_eq!(
        folder(KeyState::Absent).line(file),
        "fscrypt folder /home/ann/private (key absent): removing one file does not destroy its key; the whole folder shares it"
    );
    assert_eq!(
        folder(KeyState::Unknown).line(file),
        "fscrypt folder /home/ann/private: removing one file does not destroy its key; the whole folder shares it"
    );
    assert_eq!(
        folder(KeyState::Present).line(Path::new("/home/ann/private")),
        "fscrypt folder /home/ann/private (key present): erasing it does not destroy its key"
    );
}

#[test]
fn fact_lines_fall_back_to_the_targets_folder_and_add_the_container() {
    let fscrypt = ext4(Encryption::Fscrypt);
    let none = KeyFacts::default();
    assert!(none.is_empty());
    let file = Path::new("/home/ann/private/notes.md");
    assert_eq!(
        none.fact_lines(file, &facts(TargetKind::File, fscrypt.clone())),
        ["fscrypt folder /home/ann/private: removing one file does not destroy its key"]
    );
    let dir = Path::new("/home/ann/private");
    assert_eq!(
        none.fact_lines(dir, &facts(TargetKind::Dir, fscrypt.clone())),
        ["fscrypt folder /home/ann/private: removing one file does not destroy its key"]
    );
    assert!(
        none.fact_lines(dir, &facts(TargetKind::Dir, ext4(Encryption::DmCrypt)))
            .is_empty()
    );
    let both = KeyFacts {
        fscrypt: Some(FscryptFolder {
            folder: PathBuf::from("/home/ann"),
            key: KeyState::Present,
        }),
        container: Some(vault(Place::default())),
    };
    assert!(!both.is_empty());
    let lines = both.fact_lines(file, &facts(TargetKind::File, fscrypt));
    assert_eq!(lines.len(), 2);
    assert!(lines[0].starts_with("fscrypt folder /home/ann (key present): "));
    assert!(lines[1].starts_with("inside the luks container /home/ann/vault.img: "));
}

#[test]
fn texts_never_promise_more_than_the_key() {
    let container = vault(Place::default());
    let detail = container.detail();
    for text in [
        container.line(),
        detail.fact,
        detail.action.unwrap_or_default(),
        detail.limits,
    ] {
        assert_eq!(text, text.to_lowercase(), "{text}");
        for word in ["unrecoverable", "forever", "gone", "safe"] {
            assert!(!text.contains(word), "{text}");
        }
    }
}

#[test]
fn links_and_other_targets_have_no_key_facts() {
    let mut volume = ext4(Encryption::DmCrypt);
    volume.layers = Some(Layers {
        luks_container: true,
        ..Layers::default()
    });
    for kind in [TargetKind::Link, TargetKind::Other] {
        assert!(
            detect(
                Path::new("/home/ann/vault-mnt/a"),
                &facts(kind, volume.clone())
            )
            .is_empty()
        );
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::HashMap;

    use super::*;
    use crate::storage::LuksContainer;
    use crate::storage::fscrypt::{KeyRef, KeyStatus, Policy, Reader};

    #[test]
    fn a_luks_container_from_the_layers_walk_becomes_the_container_fact() {
        let mut volume = ext4(Encryption::DmCrypt);
        volume.layers = Some(Layers {
            crypt: true,
            luks: true,
            luks_container: true,
            other: true,
            container: Some(LuksContainer {
                mapping: Some("vault".to_owned()),
                version: Some(2),
                // a file that does not exist here may name another file: it is not named.
                file: Some(PathBuf::from("/nonexistent/mudo-test/vault.img")),
            }),
            ..Layers::default()
        });
        let found = detect(
            Path::new("/home/ann/vault-mnt/notes.md"),
            &facts(TargetKind::File, volume.clone()),
        );
        assert_eq!(found.fscrypt, None);
        assert_eq!(
            found.container,
            Some(Container {
                path: None,
                ..vault(Place::default())
            })
        );
        // a loop device over a device: not a container file either.
        if let Some(Layers {
            container: Some(container),
            ..
        }) = volume.layers.as_mut()
        {
            container.file = Some(PathBuf::from("/dev/null"));
        }
        let found = detect(
            Path::new("/home/ann/vault-mnt/notes.md"),
            &facts(TargetKind::File, volume.clone()),
        );
        assert_eq!(found.container.and_then(|container| container.path), None);
        // two containers in the stack: the fact stays, with nothing named.
        volume.layers = Some(Layers {
            luks_container: true,
            ..Layers::default()
        });
        let found = detect(
            Path::new("/home/ann/vault-mnt"),
            &facts(TargetKind::Dir, volume),
        )
        .container
        .unwrap();
        assert_eq!(
            (found.path, found.mapping, found.kind),
            (None, None, ContainerKind::Luks { version: None })
        );
    }

    #[test]
    fn the_place_of_a_container_file_finds_its_sync_folder() {
        let dir = tempfile::tempdir().unwrap();
        let sync = std::path::absolute(dir.path().join("Dropbox")).unwrap();
        std::fs::create_dir(&sync).unwrap();
        let image = sync.join("vault.img");
        std::fs::write(&image, b"luks").unwrap();
        let mut volume = ext4(Encryption::DmCrypt);
        volume.layers = Some(Layers {
            luks_container: true,
            container: Some(LuksContainer {
                file: Some(image.clone()),
                ..LuksContainer::default()
            }),
            ..Layers::default()
        });
        let container = detect(Path::new("/mnt/a"), &facts(TargetKind::File, volume))
            .container
            .unwrap();
        assert_eq!(container.path, Some(image));
        assert_eq!(container.place.sync, Some(sync));
        // without the volume details of an erase run, no snapshot tool starts.
        assert_eq!(container.place.snapshots, None);
        assert_eq!(container.place.could_not_check, None);
    }

    #[test]
    fn v1_keys_are_present_or_unknown_and_v2_keys_can_be_absent() {
        let (v1, v2) = (KeyRef::V1([1; 8]), KeyRef::V2([2; 16]));
        assert_eq!(
            platform::key_state(v2, Some(KeyStatus::Absent)),
            KeyState::Absent
        );
        assert_eq!(
            platform::key_state(v1, Some(KeyStatus::Absent)),
            KeyState::Unknown
        );
        for key in [v1, v2] {
            assert_eq!(
                platform::key_state(key, Some(KeyStatus::Present)),
                KeyState::Present
            );
            assert_eq!(
                platform::key_state(key, Some(KeyStatus::IncompletelyRemoved)),
                KeyState::Present
            );
            assert_eq!(platform::key_state(key, None), KeyState::Unknown);
        }
    }

    /// every directory below `/home/ann/private` has the same v2 policy, on one filesystem.
    struct Private(HashMap<&'static str, bool>);

    impl Reader for Private {
        fn policy(&self, dir: &Path) -> Option<Policy> {
            let encrypted = *self.0.get(dir.to_str()?)?;
            let mut bytes = vec![2, 1, 4, 2, 0, 0, 0, 0];
            bytes.extend([7; 16]);
            encrypted.then(|| Policy::parse(&bytes)).flatten()
        }

        fn device(&self, dir: &Path) -> Option<u64> {
            self.0.contains_key(dir.to_str()?).then_some(1)
        }

        fn key_status(&self, _dir: &Path, _key: KeyRef) -> Option<KeyStatus> {
            Some(KeyStatus::Absent)
        }
    }

    #[test]
    fn a_file_starts_the_fscrypt_walk_at_its_directory() {
        let reader = Private(HashMap::from([
            ("/", false),
            ("/home", false),
            ("/home/ann", false),
            ("/home/ann/private", true),
            ("/home/ann/private/notes", true),
        ]));
        let expected = Some(FscryptFolder {
            folder: PathBuf::from("/home/ann/private"),
            key: KeyState::Absent,
        });
        assert_eq!(
            platform::fscrypt_folder(
                Path::new("/home/ann/private/notes/a.md"),
                TargetKind::File,
                &reader
            ),
            expected
        );
        assert_eq!(
            platform::fscrypt_folder(
                Path::new("/home/ann/private/notes"),
                TargetKind::Dir,
                &reader
            ),
            expected
        );
        assert_eq!(
            platform::fscrypt_folder(Path::new("/home/ann/a.md"), TargetKind::File, &reader),
            None
        );
    }

    /// the real directory `private` is encrypted; every other one is not.
    struct Resolved(PathBuf);

    impl Reader for Resolved {
        fn policy(&self, dir: &Path) -> Option<Policy> {
            let mut bytes = vec![2, 1, 4, 2, 0, 0, 0, 0];
            bytes.extend([7; 16]);
            (dir == self.0).then(|| Policy::parse(&bytes)).flatten()
        }

        fn device(&self, _dir: &Path) -> Option<u64> {
            Some(1)
        }

        fn key_status(&self, _dir: &Path, _key: KeyRef) -> Option<KeyStatus> {
            Some(KeyStatus::Present)
        }
    }

    #[test]
    fn a_target_through_a_linked_directory_finds_the_real_folder() {
        let dir = tempfile::tempdir().unwrap();
        let private = dir.path().join("private");
        std::fs::create_dir(&private).unwrap();
        let private = std::fs::canonicalize(&private).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&private, &link).unwrap();
        let reader = Resolved(private.clone());
        let folder = FscryptFolder {
            folder: private.clone(),
            key: KeyState::Present,
        };
        assert_eq!(
            platform::fscrypt_folder(&link.join("notes.md"), TargetKind::File, &reader),
            Some(folder.clone())
        );
        assert_eq!(
            platform::fscrypt_folder(&link.join("..").join("link"), TargetKind::Dir, &reader),
            Some(folder.clone())
        );
        // the folder named through the link is still the folder itself.
        assert!(
            folder
                .line(&link)
                .ends_with(": erasing it does not destroy its key")
        );
    }

    /// this host's test directory is not encrypted: the real reads find no key.
    #[test]
    fn a_real_unencrypted_target_has_no_key_facts() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a");
        std::fs::write(&file, b"a").unwrap();
        let facts = crate::assessment::target::observe(&file);
        assert!(!facts.volume.fscrypt());
        assert!(detect(&file, &facts).is_empty());
        assert_eq!(
            platform::fscrypt_folder(&file, TargetKind::File, &crate::storage::fscrypt::Kernel),
            None
        );
    }
}
