use super::*;

fn character(keys: &[(f64, f64)]) -> Result<Clip, &'static str> {
    let mut data = vec![2666.];
    for _ in 0..TRACK_COUNT {
        data.extend([0., 1., 0., 0., 0., 1., 0., 0.]);
    }
    data.extend([0., 1., 0., keys.len() as f64]);
    for &(time, slot) in keys {
        data.extend([time, slot]);
    }
    data.extend([2., 6., 7.]);
    Clip::read(&mut Reader { data: &data, at: 0 })
}

#[test]
fn discrete_keys_keep_their_cursor_across_equal_times_and_rewinds() {
    let mut clip = character(&[
        (0., 1.),
        (1333., 0.),
        (1500., 1.),
        (1333., 0.),
        (1666., 1.),
        (2666., 0.),
    ])
    .unwrap();
    let cases = [
        (0, 0, 1.),
        (1332, 0, 1.),
        (1333, 0, 1.),
        (1334, 1, 0.),
        (1499, 1, 0.),
        (1500, 1, 0.),
        (1501, 3, 0.),
        (1501, 3, 0.),
        (1333, 3, 0.),
        (1665, 3, 0.),
        (1666, 3, 0.),
        (1667, 4, 1.),
        (1666, 4, 1.),
        (1665, 3, 0.),
        (1332, 0, 1.),
        (2665, 4, 1.),
        (2666, 0, 1.),
        (2667, 0, 1.),
        (2666 + 1501, 3, 0.),
    ];
    for origin in [1, 5000] {
        clip.reset();
        assert_eq!(clip.face_key, 0);
        for (elapsed, key, slot) in cases {
            let (_, root, face) = clip.sample(origin + elapsed).unwrap();
            assert_eq!((clip.face_key, root, face), (key, slot, 6. + slot));
        }
    }
}

#[test]
fn equal_time_records_are_crossed_together_without_collapsing_slots() {
    let mut clip = character(&[(0., 0.), (10., 0.), (10., 1.), (20., 0.)]).unwrap();
    clip.sample(1).unwrap();
    for (elapsed, key, face) in [(10, 0, 6.), (11, 2, 7.), (10, 2, 7.), (9, 0, 6.)] {
        assert_eq!(clip.sample(1 + elapsed).unwrap().2, face);
        assert_eq!(clip.face_key, key);
    }
}

#[test]
fn invalid_face_slots_fail_only_when_selected() {
    for invalid in [-1., 0.5, 2.] {
        let mut clip = character(&[(0., 0.), (20., 1.), (10., invalid), (40., 0.)]).unwrap();
        assert_eq!(clip.sample(1).unwrap().2, 6.);
        assert_eq!(clip.sample(21).unwrap().2, 6.);
        assert_eq!(clip.sample(22), Err("Character face slot"));
    }
}

#[test]
fn face_times_stay_unsigned_and_integral_and_prs_stays_ordered() {
    for time in [-1., 0.5, u32::MAX as f64 + 1.] {
        assert_eq!(character(&[(time, 0.)]).err(), Some("Actor key time/order"));
    }
    fn descending<const N: usize>() {
        let mut data = vec![0., 1., 0., 2., 20.];
        data.extend([0.; N]);
        data.push(10.);
        data.extend([0.; N]);
        assert_eq!(
            Track::<N>::read(&mut Reader { data: &data, at: 0 }).err(),
            Some("Actor key time/order")
        );
    }
    descending::<1>();
    descending::<3>();
    descending::<4>();
}
