//! In-memory PE-shaped data for version parsing only. Never executable.
use super::{Architecture, Version};

pub fn app_fixture(arch: Architecture, version: Version) -> Vec<u8> {
    let mut image = vec![0; 640];
    image[..2].copy_from_slice(b"MZ");
    image[60] = 64;
    let pe = &mut image[64..];
    pe[..4].copy_from_slice(b"PE\0\0");
    let machine: u16 = match arch {
        Architecture::X64 => 0x8664,
        Architecture::Arm64 => 0xaa64,
    };
    pe[4..6].copy_from_slice(&machine.to_le_bytes());
    pe[6] = 1;
    pe[20] = 240;
    pe[24..26].copy_from_slice(&0x20b_u16.to_le_bytes());
    for (offset, value) in [
        (152, 4096u32),
        (156, 92),
        (264 + 12, 4096),
        (264 + 16, 92),
        (264 + 20, 512),
    ] {
        pe[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    let info = &mut image[512..];
    info[0] = 92;
    info[2] = 52;
    for (index, byte) in b"VS_VERSION_INFO".iter().enumerate() {
        info[6 + 2 * index] = *byte;
    }
    info[40..44].copy_from_slice(&0xFEEF04BDu32.to_le_bytes());
    info[48] = version.1;
    info[50] = version.0;
    info[54..56].copy_from_slice(&version.2.to_le_bytes());
    image
}
