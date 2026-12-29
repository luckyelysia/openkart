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

#[test]
fn route_ranking_uses_the_previous_frame_but_crossings_are_live() {
    let mut race = Knockout::new(KnockoutMode::Rank, 3, 3).unwrap();
    let start = [(3., (3, 7, 10.)), (3., (3, 8, 1.)), (3., (3, 6, 100.))];
    let crossing = [(3., (3, 6, 10.)), (4., (4, 0, 0.)), (3., (3, 7, 20.))];
    race.update_from_routes(&start).unwrap();
    assert!(race.retired().is_empty());
    race.update_from_routes(&crossing).unwrap();
    assert_eq!(race.retired(), [2]);
    assert!(race.failed());

    race.reset();
    let leading = [(3., (3, 7, 10.)), (3., (3, 7, 9.)), (3., (2, 9, 99.))];
    race.update_from_routes(&leading).unwrap();
    assert!(!race.complete() && !race.failed() && race.retired().is_empty());
    race.update_from_routes(&crossing).unwrap();
    assert_eq!(race.retired(), [1, 2]);
    assert!(race.complete() && !race.failed());

    race.reset();
    race.update_from_routes(&start).unwrap();
    let mut simultaneous = crossing;
    simultaneous[0].0 = 4.;
    race.update_from_routes(&simultaneous).unwrap();
    assert!(race.complete() && !race.failed() && race.retired().is_empty());
}

#[test]
fn route_ties_favor_higher_slots_and_reset_discards_the_previous_order() {
    let mut race = Knockout::new(KnockoutMode::Rank, 3, 3).unwrap();
    let tie = [(1., (0, 0, -0.)), (1., (0, 0, 0.)), (1., (0, 0, 0.))];
    let mut ahead = tie;
    ahead[0].1 = (0, 0, 1.);
    race.update_from_routes(&ahead).unwrap();
    race.reset();
    race.update_from_routes(&tie).unwrap();
    race.update_from_routes(&ahead).unwrap();
    assert!(race.retired().is_empty());
    race.update_from_routes(&tie).unwrap();
    assert_eq!(race.retired(), [2, 1]);
    assert!(race.complete());
}
