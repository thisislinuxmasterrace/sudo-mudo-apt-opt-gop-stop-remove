use super::*;

fn descriptor(size: usize) -> Vec<u8> {
    let mut bytes = vec![0; size];
    let value = (size as u32).to_le_bytes();
    bytes[..4].copy_from_slice(&value);
    bytes[4..8].copy_from_slice(&value);
    bytes
}

#[test]
fn parses_bounded_bus_and_seek_descriptors() {
    let mut device = descriptor(size_of::<STORAGE_DEVICE_DESCRIPTOR>());
    let bus = offset_of!(STORAGE_DEVICE_DESCRIPTOR, BusType);
    device[bus..bus + 4].copy_from_slice(&BusTypeNvme.to_le_bytes());
    assert_eq!(bus_type(&device), Some(BusTypeNvme));
    assert_eq!(bus_type(&device[..bus + 3]), None);
    let mut seek = descriptor(size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>());
    let flag = offset_of!(DEVICE_SEEK_PENALTY_DESCRIPTOR, IncursSeekPenalty);
    assert_eq!(seek_penalty(&seek), Some(false));
    seek[flag] = 1;
    assert_eq!(seek_penalty(&seek), Some(true));
    seek[flag] = 2;
    assert_eq!(seek_penalty(&seek), None);
    seek[0..4].fill(0);
    assert_eq!(seek_penalty(&seek), None);
}

#[test]
fn extent_count_and_disk_numbers_are_bounded() {
    assert_eq!(
        offset_of!(Extents, extents),
        offset_of!(VOLUME_DISK_EXTENTS, Extents)
    );
    let mut extents = Extents {
        count: 2,
        extents: [DISK_EXTENT::default(); MAX_EXTENTS],
    };
    for (index, number) in [7, 12].into_iter().enumerate() {
        extents.extents[index] = DISK_EXTENT {
            DiskNumber: number,
            StartingOffset: 0,
            ExtentLength: 4096,
        };
    }
    let required = offset_of!(Extents, extents) + 2 * size_of::<DISK_EXTENT>();
    assert_eq!(disk_numbers(&extents, required), Some([7, 12].into()));
    assert_eq!(disk_numbers(&extents, required - 1), None);
    extents.extents[1].DiskNumber = 7;
    assert_eq!(disk_numbers(&extents, required), Some([7].into()));
    extents.extents[1].ExtentLength = 0;
    assert_eq!(disk_numbers(&extents, required), None);
    extents.count = u32::MAX;
    assert_eq!(disk_numbers(&extents, required), None);
}

#[test]
fn all_extents_need_to_agree_and_seek_remains_a_hint() {
    let flash = Evidence::reported((), Source::NvmeBus);
    let no_seek = Evidence::reported(false, Source::SeekPenaltyDescriptor);
    assert_eq!(
        agreed_facts([(Some(BusTypeNvme), Some(false)); 2].into_iter()),
        (flash, no_seek.clone())
    );
    assert_eq!(
        agreed_facts([(Some(BusTypeNvme), Some(false)), (Some(1), Some(false))].into_iter()),
        (Evidence::Unknown, no_seek)
    );
    assert_eq!(
        agreed_facts([(Some(BusTypeNvme), Some(false)), (None, Some(true))].into_iter()),
        (Evidence::Unknown, Evidence::Unknown)
    );
    assert_eq!(
        agreed_facts([(Some(1), None)].into_iter()),
        (Evidence::Unknown, Evidence::Unknown)
    );
}

#[test]
fn a_virtual_disk_file_needs_every_disk_on_the_file_backed_bus() {
    let virtual_bus = Some(BusTypeFileBackedVirtual);
    assert!(all_file_backed([virtual_bus].into_iter()));
    assert!(all_file_backed([virtual_bus, virtual_bus].into_iter()));
    assert!(!all_file_backed(
        [virtual_bus, Some(BusTypeNvme)].into_iter()
    ));
    assert!(!all_file_backed([virtual_bus, None].into_iter()));
    assert!(!all_file_backed(std::iter::empty()));
}
