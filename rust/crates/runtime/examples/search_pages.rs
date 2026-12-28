//! Release-only synthetic comparison. The baseline stores every match,
//! as the previous dashboard did. Both sides use the same display matcher.
#![forbid(unsafe_code)]
use coderim_runtime::activity::{IndexItem, chat_page, matching_visible_chats};
use jiff::tz::TimeZone;
use std::hint::black_box;
use std::num::NonZeroUsize;
use std::time::Instant;

const SIZE: usize = 50;
const RUNS: usize = 9;

fn pagination(items: &[IndexItem], case: &str, query: &str, page: usize) {
    let mut times = [[0u128; RUNS]; 2];
    let mut storage = [0; 2];
    let mut count = 0;
    for round in 0..=RUNS {
        let mut samples = [Vec::new(), Vec::new()];
        for side in [round % 2, 1 - round % 2] {
            let start = Instant::now();
            let hits = matching_visible_chats(
                black_box(items),
                coderim_storage::DisplaySearch::localized(query),
                &TimeZone::UTC,
                true,
                true,
            )
            .filter(|(_, row)| row.index_only);
            let (len, offset, rows, capacity) = if side == 0 {
                let all = hits.collect::<Vec<_>>();
                let offset = page.min(all.len().saturating_sub(1) / SIZE) * SIZE;
                let shown = all
                    .iter()
                    .skip(offset)
                    .take(SIZE)
                    .map(|r| r.0)
                    .collect::<Vec<_>>();
                (all.len(), offset, shown, all.capacity())
            } else {
                let result = chat_page(hits, page, NonZeroUsize::new(SIZE).unwrap());
                let shown = result.entries.iter().map(|r| r.0).collect::<Vec<_>>();
                (
                    result.total,
                    result.offset,
                    shown,
                    result.entries.capacity(),
                )
            };
            if round > 0 {
                times[side][round - 1] = start.elapsed().as_nanos();
            }
            storage[side] = capacity * std::mem::size_of::<(usize, &IndexItem)>();
            if side == round % 2 {
                count = len;
            } else {
                assert_eq!(count, len);
            }
            assert_eq!(offset, page.min(len.saturating_sub(1) / SIZE) * SIZE);
            samples[side] = black_box(rows);
        }
        assert_eq!(samples[0], samples[1]);
    }
    print!("pages,{},{case},{count}", items.len());
    emit(times, storage);
}

fn emit(mut times: [[u128; RUNS]; 2], storage: [usize; 2]) {
    for samples in &mut times {
        samples.sort_unstable();
        print!(",{}", samples[RUNS / 2]);
    }
    println!(",{},{}", storage[0], storage[1]);
}

fn ranking(len: usize) {
    let items = (0..len)
        .map(|i| ((i * 37) % 113, format!("model-{i:06}")))
        .collect::<Vec<_>>();
    let mut times = [[0; RUNS]; 2];
    let cmp = |a: &&(usize, String), b: &&(usize, String)| b.0.cmp(&a.0).then(a.1.cmp(&b.1));
    for round in 0..=RUNS {
        let mut first = Vec::new();
        for side in [round % 2, 1 - round % 2] {
            let mut order = items.iter().collect::<Vec<_>>();
            let start = Instant::now();
            if side == 0 {
                order.sort_unstable_by(cmp);
                order.truncate(5);
            } else {
                order.select_nth_unstable_by(5, cmp);
                order.truncate(5);
                order.sort_unstable_by(cmp);
            }
            if round > 0 {
                times[side][round - 1] = start.elapsed().as_nanos();
            }
            if first.is_empty() {
                first = black_box(order);
            } else {
                assert_eq!(order, first);
            }
        }
    }
    print!("rank,{len},top-five,5");
    emit(times, [len * std::mem::size_of::<usize>(); 2]);
}

fn main() {
    println!(
        "kind,entries,query,matches,full_median_ns,partial_median_ns,full_vec_bytes,partial_vec_bytes"
    );
    for len in [10_000, 100_000] {
        let items = (0..len)
            .map(|i| IndexItem {
                id: format!("test-{i:06}"),
                key: format!("local-{i}"),
                title: if i % 2000 == 0 {
                    "rare result"
                } else {
                    "common title"
                }
                .into(),
                project: "Common workspace".into(),
                at: 1_700_000_000_000,
                index_only: true,
                ..Default::default()
            })
            .collect::<Vec<_>>();
        for (case, query, page) in [
            ("blank", "", 0),
            ("almost-all", "common title", 1),
            ("sparse", "rare", 0),
            ("none", "no-match", 0),
            ("same-minute", "2023-11", 3),
            ("last", "", len / SIZE - 1),
            ("expired", "common", usize::MAX),
        ] {
            pagination(&items, case, query, page);
        }
        ranking(len);
    }
}
