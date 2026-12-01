//! Reconcile remembered provider IDs with their current registration order.
use std::slice;

const LIMIT: usize = 4096;
const END: u16 = u16::MAX;
const CONSUMED: u16 = u16::MAX - 1;

/// # Safety
/// All buffers must be valid, aligned, and non-overlapping for their indicated
/// lengths. The caller owns them throughout this call; no pointers are retained.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_arrange_providers(
    items: *const u16,
    item_count: u16,
    preferences: *const u16,
    preference_count: u16,
    group_count: u16,
    positions: *mut u16,
) -> u8 {
    let n = usize::from(item_count);
    let m = usize::from(preference_count);
    if !(1..=LIMIT).contains(&n)
        || !(1..=LIMIT).contains(&m)
        || group_count == 0
        || group_count > preference_count
        || items.is_null()
        || preferences.is_null()
        || positions.is_null()
    {
        return 0;
    }
    // SAFETY: lengths are bounded above and nonzero; the host supplies unique output.
    let (items, preferences, positions) = unsafe {
        (
            slice::from_raw_parts(items, n),
            slice::from_raw_parts(preferences, m),
            slice::from_raw_parts_mut(positions, n),
        )
    };
    let mut heads = vec![END; usize::from(group_count)];
    let mut next = vec![END; n];
    for (index, &group) in items.iter().enumerate().rev() {
        if group == END {
            continue;
        }
        let Some(head) = heads.get_mut(usize::from(group)) else {
            return 0;
        };
        next[index] = *head;
        *head = index as u16;
    }

    let mut output = positions.iter_mut();
    for &group in preferences {
        let Some(head) = heads.get_mut(usize::from(group)) else {
            return 0;
        };
        if *head != END {
            let first = *head;
            *head = std::mem::replace(&mut next[usize::from(first)], CONSUMED);
            // Each item can be consumed once; the output has exactly n slots.
            if let Some(position) = output.next() {
                *position = first;
            }
        }
    }
    for (position, (index, _)) in output.zip(
        next.iter()
            .enumerate()
            .filter(|(_, slot)| **slot != CONSUMED),
    ) {
        *position = index as u16;
    }
    1
}

/// Select each registered row at its first appearance in the saved order.
/// Remaining rows follow registration order. Unknown ranks have no effect.
///
/// # Safety
/// The caller lends separate aligned arrays of `preference_count` readable
/// ranks and `count` writable indices for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_order_registered_providers(
    preferences: *const u16,
    preference_count: usize,
    count: u16,
    positions: *mut u16,
) -> u8 {
    let n = usize::from(count);
    if !(1..=LIMIT).contains(&n)
        || !(1..=LIMIT).contains(&preference_count)
        || preferences.is_null()
        || positions.is_null()
    {
        return 0;
    }
    // SAFETY: both nonempty lengths are bounded and the host owns the buffers.
    let (saved, positions) = unsafe {
        (
            slice::from_raw_parts(preferences, preference_count),
            slice::from_raw_parts_mut(positions, n),
        )
    };
    let mut seen = [0u64; LIMIT.div_ceil(64)];
    let mut emitted = 0;
    for rank in saved.iter().copied().chain(0..count) {
        let index = usize::from(rank);
        if index >= n {
            continue;
        }
        let mask = 1u64 << (index % 64);
        let word = &mut seen[index / 64];
        if *word & mask == 0 {
            *word |= mask;
            positions[emitted] = rank;
            emitted += 1;
            if emitted == n {
                break;
            }
        }
    }
    1
}

/// # Safety
/// For a nonempty list the caller lends count aligned, readable ranks for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_provider_update_slot(items: *const u16, count: u16, rank: u16) -> i32 {
    if rank == u16::MAX || count > 4096 {
        return -1;
    }
    if count == 0 {
        return 0;
    }
    if items.is_null() {
        return -1;
    }
    // SAFETY: item_count is nonzero, bounded and borrowed for this call.
    let ranks = unsafe { std::slice::from_raw_parts(items, usize::from(count)) };
    if ranks.last() == Some(&u16::MAX) || ranks.windows(2).any(|pair| pair[0] >= pair[1]) {
        return -1;
    }
    ranks.partition_point(|&other| other < rank) as i32
}
