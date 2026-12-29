use std::fs;
use std::path::Path;

use super::*;

fn disk_fixture(root: &Path) -> Target {
    let sys = root.join("fixture-disk");
    fs::create_dir_all(sys.join("queue")).unwrap();
    fs::create_dir(sys.join("holders")).unwrap();
    fs::write(sys.join("queue/logical_block_size"), "512\n").unwrap();
    fs::write(sys.join("queue/rotational"), "1\n").unwrap();
    fs::write(sys.join("size"), "2\n").unwrap();
    fs::write(sys.join("dev"), "0:0\n").unwrap();
    let path = root.join("data");
    Target {
        shown: path.clone(),
        typed: path.to_str().unwrap().to_owned(),
        path,
        name: "fixture-disk".to_owned(),
        sys,
        partition: false,
        rdev: 0,
    }
}

#[test]
fn inspection_reads_partition_layout_without_treating_attributes_as_partitions() {
    let dir = tempfile::tempdir().unwrap();
    let target = disk_fixture(dir.path());
    let sys = target.sys.join("fixture-partition");
    fs::create_dir_all(sys.join("holders")).unwrap();
    fs::write(sys.join("partition"), "1\n").unwrap();
    fs::write(sys.join("start"), "1\n").unwrap();
    fs::write(sys.join("size"), "1\n").unwrap();
    fs::write(sys.join("dev"), "0:12345\n").unwrap();
    fs::write(target.sys.join("diskseq"), "19\n").unwrap();

    let observed = inspect(&target).unwrap();
    assert_eq!(observed.disk_sequence, Some(19));
    assert_eq!(observed.size, 1024);
    assert_eq!(
        observed.partitions,
        [Partition {
            name: "fixture-partition".to_owned(),
            bytes: 512..1024,
        }]
    );

    fs::write(target.sys.join("dev"), "0:1\n").unwrap();
    let error = inspect(&target).unwrap_err();
    assert!(error.contains("is device 0:1, not 0:0"));
}

#[test]
fn recheck_detects_each_mismatch_in_facts_number_or_size() {
    let dir = tempfile::tempdir().unwrap();
    let mut target = disk_fixture(dir.path());
    let mut file = fs::File::create(&target.path).unwrap();
    file.set_len(1024).unwrap();
    let evidence = inspect(&target).unwrap();

    assert!(super::super::unchanged(&target, &evidence, &mut file).unwrap());
    file.set_len(2048).unwrap();
    assert!(!super::super::unchanged(&target, &evidence, &mut file).unwrap());
    file.set_len(1024).unwrap();

    fs::write(target.sys.join("queue/rotational"), "0\n").unwrap();
    assert!(!super::super::unchanged(&target, &evidence, &mut file).unwrap());

    target.rdev = nix::sys::stat::makedev(0, 1);
    fs::write(target.sys.join("dev"), "0:1\n").unwrap();
    let different_number = inspect(&target).unwrap();
    assert!(!super::super::unchanged(&target, &different_number, &mut file).unwrap());
}

#[test]
fn recheck_reads_the_disk_sequence_from_the_descriptor_and_fails_without_one() {
    let dir = tempfile::tempdir().unwrap();
    let target = disk_fixture(dir.path());
    fs::write(target.sys.join("diskseq"), "19\n").unwrap();
    let mut file = tempfile::tempfile().unwrap();
    file.set_len(1024).unwrap();
    let evidence = inspect(&target).unwrap();
    assert_eq!(evidence.disk_sequence, Some(19));

    // a regular file has no disk sequence: the ioctl fails, and the recheck reports it instead of passing.
    let error = super::super::unchanged(&target, &evidence, &mut file).unwrap_err();
    assert!(
        error.contains("could not read the disk sequence"),
        "{error}"
    );
}

#[test]
fn inspection_matches_mount_numbers_without_a_block_source_path() {
    use std::os::unix::fs::MetadataExt;

    let dir = tempfile::tempdir().unwrap();
    let mut target = disk_fixture(dir.path());
    target.rdev = fs::metadata("/proc").unwrap().dev();
    let major = libc::major(target.rdev);
    let minor = libc::minor(target.rdev);
    fs::write(target.sys.join("dev"), format!("{major}:{minor}\n")).unwrap();

    let evidence = inspect(&target).unwrap();
    assert!(evidence.mounts.contains(&(target.name, "/proc".into())));
}
