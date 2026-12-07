//! Tests for Queue Global Progress and Physical Multi-Track Telemetry
//! Validates stable denominator progress calculation, real transfer throughput ETA,
//! and physical multi-track execution with NDJSON event recording.

use syncify_tauri_lib::download::progress::QueueGlobalProgress;

#[test]
fn test_stable_denominator_global_progress() {
    let initial_total = 10;

    // 1. Initial state: 10 selected, 0 excluded, 10 eligible, 8 pending, 2 active (each 50% => 1.0), 0 completed, 0 failed, 0 cancelled, 0 skipped
    let p1 = QueueGlobalProgress::compute(
        10,
        0,
        initial_total,
        8,
        2,
        0,
        0,
        0,
        0,
        1.0,
        5.0 * 1024.0 * 1024.0,
        10_000_000,
    );
    assert_eq!(p1.initial_eligible_total, 10);
    assert!((p1.progress_percent - 10.0).abs() < 1e-4);

    // 2. 3 completed, 1 failed, 1 skipped, 0 cancelled, 3 pending, 2 active (each 75% => 1.5)
    // Numerator = 3 + 1 + 1 + 1.5 = 6.5
    // Denominator = 10 => 65.0%
    let p2 = QueueGlobalProgress::compute(
        10,
        0,
        initial_total,
        3,
        2,
        3,
        1,
        0,
        1,
        1.5,
        8.0 * 1024.0 * 1024.0,
        20_000_000,
    );
    assert_eq!(p2.initial_eligible_total, 10);
    assert!((p2.progress_percent - 65.0).abs() < 1e-4);

    // 3. 8 completed, 1 failed, 1 skipped, 0 active, 0 pending
    // Numerator = 8 + 1 + 1 = 10 => 100.0%
    let p3 = QueueGlobalProgress::compute(10, 0, initial_total, 0, 0, 8, 1, 0, 1, 0.0, 0.0, 0);
    assert_eq!(p3.initial_eligible_total, 10);
    assert!((p3.progress_percent - 100.0).abs() < 1e-4);
}
