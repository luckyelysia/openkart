use openkart_rules::lifecycle_rules::knockout::{Knockout, KnockoutMode};

#[test]
fn rival_crossing_does_not_skip_other_eliminations_in_the_same_frame() {
    let mut race = Knockout::new(KnockoutMode::Rank, 3, 3).unwrap();
    race.update_from_progress(&[(3., 290.), (4., 301.), (3., 280.)])
        .unwrap();
    assert_eq!(race.retired(), [2]);
    assert!(race.failed());
    assert!(!race.complete());

    race.reset();
    race.update_from_progress(&[(4., 302.), (4., 301.), (3., 280.)])
        .unwrap();
    assert!(race.retired().is_empty());
    assert!(!race.failed());
    assert!(race.complete());
}

#[test]
fn taking_the_lead_on_a_rival_finish_tick_has_the_final_verdict() {
    let mut race = Knockout::new(KnockoutMode::Rank, 2, 3).unwrap();
    // Lap detection and continuous route distance are independent inputs.
    race.update_from_progress(&[(3., 300.1), (4., 300.)])
        .unwrap();
    assert_eq!(race.retired(), [1]);
    assert!(race.complete());
    assert!(!race.failed());
}
