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
    // SAFETY: bounds and layout are checked above; the caller supplies disjoint output.
    let (groups, members) = unsafe {
        (
            std::slice::from_raw_parts_mut(groups, group_count),
            std::slice::from_raw_parts_mut(members, count),
        )
    };
    let mut start = 0;
    for (group, cursor) in groups.iter_mut().zip(&mut lengths) {
        *group = Group {
            start,
            count: *cursor,
            ..Group::default()
        };
        *cursor = start;
        start += group.count;
    }
    for (index, row) in input.iter().enumerate() {
        let next = &mut lengths[row.group as usize];
        members[*next as usize] = index as u32;
        *next += 1;
    }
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
