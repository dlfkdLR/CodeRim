// Compile with rustc --edition 2024 --test. The shipped numeric SQLite policy is called directly.
#[allow(dead_code)]
#[path = "../../../MobileRelay/migration/request_admission.rs"]
mod policy;

#[test]
fn restored_numeric_values_keep_comparison_order() {
    let values = [
        f64::NEG_INFINITY,
        -1.0,
        -0.0,
        0.0,
        0.25,
        1.0,
        (1u64 << 53) as f64,
        f64::INFINITY,
        f64::from_bits(0x7ff8000000001234),
    ];
    for present in [false, true] {
        for now in values {
            for until in values {
                for count in values {
                    for maximum in values {
                        let expected = if present && now < until {
                            if count >= maximum { 1 } else { 0 }
                        } else {
                            2
                        };
                        assert_eq!(
                            policy::durable_window(present, now, until, count, maximum),
                            expected
                        );
                    }
                }
            }
        }
    }
}
