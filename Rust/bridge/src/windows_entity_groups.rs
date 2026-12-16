//! Group the Windows dashboard's selected events without changing their source order.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Event {
    ticks: i64,
    input: i64,
    output: i64,
    group: u32,
    session: u32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
pub struct Group {
    total: i64,
    start: u32,
    count: u32,
    latest: u32,
    sessions: u32,
}

// TokenUsage.Add returns Int64.MaxValue for overflow in either direction.
fn add(left: i64, right: i64) -> i64 {
    left.checked_add(right).unwrap_or(i64::MAX)
}

/// # Safety
/// Buffers must be aligned, valid at the supplied lengths and mutually disjoint.
/// Events must remain initialized and immutable. Outputs must be exclusively
/// writable and may be uninitialized. Success fills all groups and exactly
/// `count` members. Rejected inputs leave both buffers untouched.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_entity_groups_v1(
    events: *const Event,
    count: usize,
    groups: *mut Group,
    group_count: usize,
    members: *mut u32,
    member_capacity: usize,
    sessions: usize,
) -> i32 {
    if count == 0
        || count > 1_000_000
        || group_count == 0
        || group_count > count
        || sessions == 0
        || sessions > count
        || member_capacity < count
        || events.is_null()
        || groups.is_null()
        || members.is_null()
    {
        return 0;
    }
    // SAFETY: the caller supplies valid input; count is bounded above.
    let input = unsafe { std::slice::from_raw_parts(events, count) };
    let mut lengths = vec![0u32; group_count];
    for row in input {
        if row.group as usize >= group_count || row.session as usize >= sessions {
            return 0;
        }
        lengths[row.group as usize] += 1;
    }
    if lengths.contains(&0) {
        return 0;
    }
    let mut start = 0;
    for (id, cursor) in lengths.iter_mut().enumerate() {
        let group = Group {
            start,
            count: *cursor,
            ..Group::default()
        };
        // SAFETY: lengths has exactly group_count entries. Initialize each
        // caller-owned slot once without borrowing its previous contents.
        unsafe { groups.add(id).write(group) };
        *cursor = start;
        start += group.count;
    }
    for (index, row) in input.iter().enumerate() {
        let next = &mut lengths[row.group as usize];
        // SAFETY: the validated counts sum to count <= 1_000_000, so their
        // prefix sums partition 0..count without overflow. Replaying the same
        // rows advances each cursor exactly its group's length, in source order.
        unsafe { members.add(*next as usize).write(index as u32) };
        *next += 1;
    }
    // SAFETY: both loops filled every slot in these disjoint ranges. The
    // potentially uninitialized member tail stays outside the slice.
    let (groups, members) = unsafe {
        (
            std::slice::from_raw_parts_mut(groups, group_count),
            std::slice::from_raw_parts(members, count),
        )
    };
    let mut seen = vec![u32::MAX; sessions];
    for (id, group) in groups.iter_mut().enumerate() {
        let ordered = &members[group.start as usize..(group.start + group.count) as usize];
        let mut input_total = 0;
        let mut output_total = 0;
        group.latest = ordered[0];
        for &index in ordered {
            let row = &input[index as usize];
            input_total = add(input_total, row.input);
            output_total = add(output_total, row.output);
            if row.ticks > input[group.latest as usize].ticks {
                group.latest = index;
            }
            let previous = &mut seen[row.session as usize];
            if *previous != id as u32 {
                group.sessions += 1;
                *previous = id as u32;
            }
        }
        group.total = add(input_total, output_total);
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::MaybeUninit;

    fn event(group: u32, session: u32, ticks: i64) -> Event {
        Event {
            ticks,
            input: ticks,
            output: 1,
            group,
            session,
        }
    }

    #[test]
    fn interleaved_groups_initialize_only_the_output_prefixes() {
        let events = [
            event(1, 0, 4),
            event(0, 1, 8),
            event(1, 0, 9),
            event(0, 0, 8),
            event(1, 1, 3),
        ];
        let mut groups = [MaybeUninit::<Group>::uninit(); 3];
        let mut members = [MaybeUninit::<u32>::uninit(); 6];
        let sentinel = Group {
            total: -1,
            ..Group::default()
        };
        groups[2].write(sentinel);
        members[5].write(u32::MAX);
        // SAFETY: both writable arrays are disjoint from the input and each other.
        let result = unsafe {
            cr_windows_entity_groups_v1(
                events.as_ptr(),
                events.len(),
                groups.as_mut_ptr().cast(),
                2,
                members.as_mut_ptr().cast(),
                members.len(),
                2,
            )
        };
        assert_eq!(result, 1);
        // SAFETY: success initialized two groups and five members. Both tails
        // were initialized with sentinels before the call.
        let groups = groups.map(|slot| unsafe { slot.assume_init() });
        let members = members.map(|slot| unsafe { slot.assume_init() });
        assert_eq!(members, [1, 3, 0, 2, 4, u32::MAX]);
        assert_eq!(
            groups,
            [
                Group {
                    total: 18,
                    start: 0,
                    count: 2,
                    latest: 1,
                    sessions: 2
                },
                Group {
                    total: 19,
                    start: 2,
                    count: 3,
                    latest: 2,
                    sessions: 2
                },
                sentinel,
            ]
        );
    }

    #[test]
    fn invalid_ordinals_or_empty_group_preserve_both_outputs() {
        let sentinel = Group {
            total: -1,
            ..Group::default()
        };
        for last in [event(2, 0, 2), event(1, 1, 2), event(0, 0, 2)] {
            let events = [event(0, 0, 1), last];
            let mut groups = [sentinel; 2];
            let mut members = [u32::MAX; 2];
            // SAFETY: the invalid values are inside valid, disjoint arrays.
            let result = unsafe {
                cr_windows_entity_groups_v1(
                    events.as_ptr(),
                    events.len(),
                    groups.as_mut_ptr(),
                    groups.len(),
                    members.as_mut_ptr(),
                    members.len(),
                    1,
                )
            };
            assert_eq!(result, 0);
            assert_eq!(groups, [sentinel; 2]);
            assert_eq!(members, [u32::MAX; 2]);
        }
    }
}
