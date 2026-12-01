//! sync folder roots by name: the folders that common sync clients create, and the provider each
//! name belongs to. the names change with client versions, so this list ages; a folder that a
//! client syncs under another name is not found.

use std::ffi::OsStr;

/// the sync client a root belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Provider {
    Dropbox,
    Onedrive,
    GoogleDrive,
    IcloudDrive,
    Nextcloud,
    Owncloud,
    Syncthing,
    Box,
    /// a macos file provider folder of a client not named here.
    Unknown,
}

impl Provider {
    /// the json `copies[].provider`.
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Dropbox => "dropbox",
            Self::Onedrive => "onedrive",
            Self::GoogleDrive => "google_drive",
            Self::IcloudDrive => "icloud_drive",
            Self::Nextcloud => "nextcloud",
            Self::Owncloud => "owncloud",
            Self::Syncthing => "syncthing",
            Self::Box => "box",
            Self::Unknown => "unknown",
        }
    }

    /// how the card names the provider.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the card shows the provider next")
    )]
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Dropbox => "dropbox",
            Self::Onedrive => "onedrive",
            Self::GoogleDrive => "google drive",
            Self::IcloudDrive => "icloud drive",
            Self::Nextcloud => "nextcloud",
            Self::Owncloud => "owncloud",
            Self::Syncthing => "syncthing",
            Self::Box => "box",
            Self::Unknown => "a sync client",
        }
    }
}

/// the provider whose root is a folder named `name` inside `parent`, inside `grandparent`, `None`
/// for a plain folder. a missing `parent` or `grandparent` means the folder is that close to a
/// filesystem or drive root. a syncthing folder has no name of its own: its `.stfolder` marker is
/// checked by the caller.
pub(crate) fn provider(
    name: &OsStr,
    parent: Option<&OsStr>,
    grandparent: Option<&OsStr>,
) -> Option<Provider> {
    let lower = |name: &OsStr| name.to_string_lossy().to_lowercase();
    let name = lower(name);
    let parent = parent.map(lower);
    // the macos folders below live in `~/Library`; a folder of the same name elsewhere is plain.
    let in_library = grandparent.map(lower).as_deref() == Some("library");
    match parent.as_deref() {
        // macos file provider folders: `~/Library/CloudStorage/<client>-<account>`. every folder
        // there is synced by some client.
        Some("cloudstorage") if in_library => {
            return Some(cloud_storage(&name));
        }
        // macos icloud: each folder of `~/Library/Mobile Documents` is an app's icloud container,
        // `com~apple~CloudDocs` is icloud drive itself.
        Some("mobile documents") if in_library => return Some(Provider::IcloudDrive),
        // google drive for desktop: `CloudStorage/GoogleDrive-<account>/My Drive` on macos, the
        // `My Drive` folder of its own drive letter on windows.
        Some(parent) if name == "my drive" && parent.starts_with("googledrive-") => {
            return Some(Provider::GoogleDrive);
        }
        None if name == "my drive" => return Some(Provider::GoogleDrive),
        _ => {}
    }
    let provider = match name.as_str() {
        "dropbox" => Provider::Dropbox,
        // `Dropbox (Personal)`, `Dropbox (Company)`: the business and team folders.
        name if name.starts_with("dropbox (") => Provider::Dropbox,
        "onedrive" => Provider::Onedrive,
        // `OneDrive - Company`: onedrive for business on windows.
        name if name.starts_with("onedrive - ") => Provider::Onedrive,
        "google drive" => Provider::GoogleDrive,
        "icloud drive" | "iclouddrive" | "com~apple~clouddocs" => Provider::IcloudDrive,
        "nextcloud" => Provider::Nextcloud,
        "owncloud" => Provider::Owncloud,
        _ => return None,
    };
    Some(provider)
}

/// a folder of `~/Library/CloudStorage`, by the client prefix of its name.
fn cloud_storage(name: &str) -> Provider {
    if name.starts_with("onedrive") {
        Provider::Onedrive
    } else if name.starts_with("googledrive") {
        Provider::GoogleDrive
    } else if name.starts_with("dropbox") {
        Provider::Dropbox
    } else if name.starts_with("box-") || name == "box" {
        Provider::Box
    } else if name.starts_with("icloud") {
        Provider::IcloudDrive
    } else if name.starts_with("nextcloud") {
        Provider::Nextcloud
    } else if name.starts_with("owncloud") {
        Provider::Owncloud
    } else {
        Provider::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(name: &str, parent: Option<&str>) -> Option<Provider> {
        in_folder(name, parent, Some("ann"))
    }

    fn in_folder(name: &str, parent: Option<&str>, grandparent: Option<&str>) -> Option<Provider> {
        provider(
            OsStr::new(name),
            parent.map(OsStr::new),
            grandparent.map(OsStr::new),
        )
    }

    fn in_library(name: &str, parent: &str) -> Option<Provider> {
        in_folder(name, Some(parent), Some("Library"))
    }

    #[test]
    fn linux_and_windows_home_folders_are_found_by_name() {
        for (name, expected) in [
            ("Dropbox", Provider::Dropbox),
            ("Dropbox (Personal)", Provider::Dropbox),
            ("Dropbox (Acme Inc)", Provider::Dropbox),
            ("OneDrive", Provider::Onedrive),
            ("OneDrive - Contoso", Provider::Onedrive),
            ("Google Drive", Provider::GoogleDrive),
            ("iCloudDrive", Provider::IcloudDrive),
            ("iCloud Drive", Provider::IcloudDrive),
            ("Nextcloud", Provider::Nextcloud),
            ("ownCloud", Provider::Owncloud),
        ] {
            assert_eq!(of(name, Some("ann")), Some(expected), "{name}");
        }
    }

    #[test]
    fn macos_cloud_storage_folders_name_their_client() {
        for (name, expected) in [
            ("OneDrive-Personal", Provider::Onedrive),
            ("OneDrive-Contoso", Provider::Onedrive),
            ("OneDrive-SharedLibraries-Contoso", Provider::Onedrive),
            ("GoogleDrive-ann@example.com", Provider::GoogleDrive),
            ("Dropbox", Provider::Dropbox),
            ("Dropbox-Personal", Provider::Dropbox),
            ("Box-Box", Provider::Box),
            ("SomeClient-ann", Provider::Unknown),
        ] {
            assert_eq!(in_library(name, "CloudStorage"), Some(expected), "{name}");
        }
        assert_eq!(
            in_folder(
                "My Drive",
                Some("GoogleDrive-ann@example.com"),
                Some("CloudStorage")
            ),
            Some(Provider::GoogleDrive)
        );
        assert_eq!(
            in_library("com~apple~CloudDocs", "Mobile Documents"),
            Some(Provider::IcloudDrive)
        );
        assert_eq!(
            in_library("iCloud~md~obsidian", "mobile documents"),
            Some(Provider::IcloudDrive)
        );
        assert_eq!(
            of("com~apple~CloudDocs", Some("Library")),
            Some(Provider::IcloudDrive)
        );
    }

    #[test]
    fn windows_google_drive_letter_has_my_drive_at_its_root() {
        assert_eq!(of("My Drive", None), Some(Provider::GoogleDrive));
        assert_eq!(of("My Drive", Some("ann")), None);
    }

    #[test]
    fn plain_folders_and_look_alikes_are_not_roots() {
        for name in [
            "docs",
            "dropboxes",
            "onedrive-personal",
            "GoogleDrive-ann",
            "Box",
            "box-sync",
            "sync",
            "cloud",
        ] {
            assert_eq!(of(name, Some("ann")), None, "{name}");
        }
        // folders named like the macos ones, outside `~/Library`: a project called cloudstorage.
        for (parent, grandparent) in [
            ("cloudstorage", Some("code")),
            ("CloudStorage", Some("ann")),
            ("CloudStorage", None),
            ("Mobile Documents", Some("work")),
        ] {
            assert_eq!(
                in_folder("src", Some(parent), grandparent),
                None,
                "{parent}"
            );
            assert_eq!(
                in_folder("OneDrive-Personal", Some(parent), grandparent),
                None,
                "{parent}"
            );
        }
    }

    #[test]
    fn codes_are_lowercase_snake_case_and_unique() {
        let all = [
            Provider::Dropbox,
            Provider::Onedrive,
            Provider::GoogleDrive,
            Provider::IcloudDrive,
            Provider::Nextcloud,
            Provider::Owncloud,
            Provider::Syncthing,
            Provider::Box,
            Provider::Unknown,
        ];
        let mut codes: Vec<_> = all.iter().map(|provider| provider.code()).collect();
        for code in &codes {
            assert!(code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'));
        }
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), all.len());
        assert!(all.iter().all(|provider| !provider.name().is_empty()));
    }
}
