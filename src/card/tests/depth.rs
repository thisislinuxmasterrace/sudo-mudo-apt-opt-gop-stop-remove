//! the details of `-v` and `?`.

use super::*;

#[test]
fn the_depth_view_gives_every_command_and_everything_not_checked() {
    let path = Path::new("/home/ann/proj/.env");
    let summary = file_summary(312);
    let card = card(vec![target(
        path,
        &summary,
        TargetKind::File,
        volume("btrfs", Medium::Flash, "/home"),
        proj_copies(),
    )]);
    let depth = render(&card.depth(), &output(None));
    for expected in [
        "  details\n",
        "    git: /home/ann/proj\n",
        "      tracked: yes · in history: yes · on a fetched remote branch: yes\n",
        "      → rotate a secret first: forks, clones, ci caches and the hosting service's cached views and pull request refs keep it\n",
        "      → find which remote branch: git log --remotes --oneline -1 -- .env\n",
        "      → look for other leaks: gitleaks git /home/ann/proj\n",
        "        git filter-repo --path .env --invert-paths\n",
        "    snapshots: 3 direct snapshots of the btrfs subvolume at /home\n",
        "      → list them: sudo btrfs subvolume list -s /home\n",
        "    btrfs at /home · ssd (nvme0n1) · encryption: not checked\n",
        "    → what reaches old blocks: deleting the snapshots and then erasing free space",
        "    not checked: other clones and forks; backup tools; swap; renames and unreachable objects in git;",
    ] {
        assert!(depth.contains(expected), "{expected:?} in\n{depth}");
    }
    assert!(
        !depth.contains("tmutil") && !depth.contains("zfs"),
        "{depth}"
    );
    for banned in ["unrecoverable", "guarantee", "securely", "hard disk"] {
        assert!(!depth.contains(banned), "{banned}: {depth}");
    }
}

#[test]
fn a_rotational_disk_points_at_the_free_space_and_a_flash_disk_at_trim() {
    let path = Path::new("/home/ann/old/taxes-2019.pdf");
    let summary = file_summary(10);
    let rotational = card(vec![target(
        path,
        &summary,
        TargetKind::File,
        volume("ext4", Medium::Rotational, "/home"),
        KnownCopies::default(),
    )]);
    let depth = render(&rotational.depth(), &output(None));
    assert!(
        depth.contains(&format!(
            "    → earlier versions: {} free-space /home\n",
            crate::cli::NAME
        )),
        "{depth}"
    );
    assert!(!depth.contains("what reaches old blocks"), "{depth}");
    assert!(
        depth.contains("    ext4 at /home · reported rotational · encryption: not checked\n"),
        "{depth}"
    );

    let unknown = card(vec![target(
        path,
        &summary,
        TargetKind::File,
        volume("ext4", Medium::Unknown, "/home"),
        KnownCopies::default(),
    )]);
    let depth = render(&unknown.depth(), &output(None));
    assert!(
        depth.contains("    → what the disk reports: lsblk -d -o NAME,ROTA,TRAN,MODEL\n"),
        "{depth}"
    );
    assert!(depth.contains("    → earlier versions: "), "{depth}");

    let flash = card(vec![target(
        path,
        &summary,
        TargetKind::File,
        volume("ext4", Medium::Flash, "/home"),
        KnownCopies::default(),
    )]);
    let depth = render(&flash.depth(), &output(None));
    assert!(
        depth.contains("    → what reaches old blocks: only the drive's own erase of the whole disk, or destroying the key of encryption that was on before the data was written\n"),
        "{depth}"
    );
    assert!(!depth.contains("earlier versions"), "{depth}");
}
