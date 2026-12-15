use super::*;

fn ulp(value: f32) -> f64 {
    f64::from(value.next_up()) - f64::from(value)
}

fn within_one_ulp(actual: f32, expected: f32) -> bool {
    (f64::from(actual) - f64::from(expected)).abs() <= ulp(expected)
}

#[test]
fn reopen_keeps_flex_weights_on_a_common_scale() {
    let start = [
        AxisChild {
            size: AxisSize::Fixed(px(100.)),
            min: px(100.),
            collapsed: true,
        },
        AxisChild {
            size: AxisSize::Flex(1.),
            min: px(80.),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Flex(1.),
            min: px(80.),
            collapsed: true,
        },
    ];
    let mut reopened = preview_resize(&start, 0, Some((0, true)), 600., 100., |_| true);
    assert!(!reopened[0].collapsed);
    assert_eq!(reopened[2], start[2]);
    let flex_sum = |children: &[AxisChild]| -> f32 {
        children
            .iter()
            .filter_map(|child| match child.size {
                AxisSize::Flex(weight) => Some(weight),
                AxisSize::Fixed(_) => None,
            })
            .sum()
    };
    let weights_keep_scale = within_one_ulp(flex_sum(&reopened), flex_sum(&start));

    // Ordinary Show only clears the collapsed flag; retained shares must still
    // be comparable when the hidden flexible child rejoins the layout.
    reopened[2].collapsed = false;
    let (lengths, missing) = child_lengths(&reopened, 600.);
    assert_eq!(missing, 0.);
    assert!(
        lengths
            .iter()
            .zip([100., 250., 250.])
            .all(|(&actual, expected)| within_one_ulp(actual, expected))
            && weights_keep_scale,
        "Show should resolve [100, 250, 250] with the original flex-weight sum; \
         lengths={lengths:?}, children={reopened:?}, weights_keep_scale={weights_keep_scale}"
    );
}

#[test]
fn reopen_refuses_deficit_beside_non_donating_large_flex_child() {
    // name, hidden minimum, fixed donor size, pinned flex minimum, axis length.
    type DeficitCase = (&'static str, f64, f64, f64, f64);
    let cases: [DeficitCase; 5] = [
        (
            "review decimal donor",
            80.,
            f64::from(143.99_f32),
            65_536.,
            65_679.992_187_5,
        ),
        ("huge flex, 16 px deficit", 80., 128., 1e9, 1_000_000_128.),
        // Binary fractions above 1/256 px avoid decimal input rounding.
        // The donor and axis total stay exact while the hidden minimum grows.
        ("2^-6 px deficit", 80. + 1. / 64., 144., 65_536., 65_680.),
        ("5/512 px deficit", 80. + 5. / 512., 144., 65_536., 65_680.),
        ("0.25 px deficit", 80.25, 144., 65_536., 65_680.),
    ];
    let mut failures = Vec::new();
    for (name, hidden_min, donor_size, flex_min, length) in cases {
        // Assert exact f32 representability of every input and of the deficit.
        for value in [hidden_min, donor_size, 64., flex_min, length] {
            assert_eq!(f64::from(value as f32), value, "{name}: {value}");
        }
        let deficit = hidden_min - (donor_size - 64.);
        assert_eq!(f64::from(deficit as f32), deficit, "{name}");
        assert!(deficit > ulp(hidden_min as f32) + ulp(donor_size as f32) + ulp(64.));
        assert!(donor_size + flex_min <= length, "{name}: start must fit");
        assert!(hidden_min + 64. + flex_min > length, "{name}: real deficit");

        for forward in [true, false] {
            let mut start = [
                AxisChild {
                    size: AxisSize::Fixed(px(hidden_min as f32)),
                    min: px(hidden_min as f32),
                    collapsed: true,
                },
                AxisChild {
                    size: AxisSize::Fixed(px(donor_size as f32)),
                    min: px(64.),
                    collapsed: false,
                },
                AxisChild {
                    size: AxisSize::Flex(1.),
                    min: px(flex_min as f32),
                    collapsed: false,
                },
            ];
            let (handle, open, target, pinned) = if forward {
                (0, (0, true), hidden_min as f32, 2)
            } else {
                start.reverse();
                (1, (2, false), (length - hidden_min) as f32, 0)
            };
            let (before, _) = child_lengths(&start, length as f32);
            assert_eq!(f64::from(before[pinned]), flex_min, "{name}: no flex room");
            assert!(before.iter().copied().map(f64::from).sum::<f64>() <= length);
            let result =
                preview_resize(&start, handle, Some(open), length as f32, target, |_| true);
            if result != start {
                let (resolved, _) = child_lengths(&result, length as f32);
                failures.push(format!(
                    "{name}, forward={forward}: must refuse {deficit}px deficit; \
                     result={result:?}, lengths={resolved:?}"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn flexible_handle_does_not_take_space_from_fixed_successors() {
    let mut sizes = [
        AxisSize::Flex(1.),
        AxisSize::Flex(1.),
        AxisSize::Fixed(px(240.)),
    ];
    assert!(resize_sizes(&mut sizes, 0, 840., 700., &[80.; 3]));
    assert_eq!(sizes[2], AxisSize::Fixed(px(240.)));
    let (lengths, _) = layout_sizes(&sizes, 840., &[80.; 3]);
    for (actual, expected) in lengths.iter().zip([520., 80., 240.]) {
        assert!((actual - expected).abs() < 0.001, "{actual} != {expected}");
    }
}

#[test]
fn a_drag_of_shrunken_fixed_children_changes_only_the_adjacent_sizes() {
    let mut sizes = [
        AxisSize::Fixed(px(240.)),
        AxisSize::Fixed(px(240.)),
        AxisSize::Fixed(px(240.)),
        AxisSize::Flex(1.),
    ];
    assert_eq!(
        layout_sizes(&sizes, 560., &[80.; 4]).0,
        [160., 160., 160., 80.]
    );
    assert!(resize_sizes(&mut sizes, 0, 560., 180., &[80.; 4]));
    assert_eq!(
        sizes,
        [
            AxisSize::Fixed(px(180.)),
            AxisSize::Fixed(px(140.)),
            AxisSize::Fixed(px(240.)),
            AxisSize::Flex(1.),
        ]
    );
    assert_eq!(
        layout_sizes(&sizes, 800., &[80.; 4]).0,
        [180., 140., 240., 240.]
    );
}

#[test]
fn dragging_a_fixed_flex_handle_preserves_other_shrunken_fixed_sizes() {
    for (mut sizes, handle, target, untouched, dragged) in [
        (
            [
                AxisSize::Fixed(px(240.)),
                AxisSize::Fixed(px(240.)),
                AxisSize::Flex(1.),
            ],
            1,
            20.,
            0,
            1,
        ),
        (
            [
                AxisSize::Flex(1.),
                AxisSize::Fixed(px(240.)),
                AxisSize::Fixed(px(240.)),
            ],
            0,
            220.,
            2,
            1,
        ),
    ] {
        assert_eq!(layout_sizes(&sizes, 400., &[80.; 3]).0[untouched], 160.);
        assert!(resize_sizes(&mut sizes, handle, 400., target, &[80.; 3]));
        assert_eq!(sizes[untouched], AxisSize::Fixed(px(240.)));
        assert_eq!(sizes[dragged], AxisSize::Fixed(px(80.)));
        let (lengths, _) = layout_sizes(&sizes, 800., &[80.; 3]);
        assert_eq!(lengths[untouched], 240.);
        assert_eq!(lengths[dragged], 80.);
    }
}

#[test]
fn a_flexible_child_dragged_to_a_zero_minimum_keeps_a_finite_share() {
    let mut sizes = [AxisSize::Fixed(px(0.)), AxisSize::Flex(1.)];
    assert!(resize_sizes(&mut sizes, 0, 10., 10., &[0.; 2]));
    assert_eq!(sizes[0], AxisSize::Fixed(px(10.)));
    assert_eq!(sizes[1], AxisSize::Flex(1.));
}

fn assert_reopen_preserves_minima_and_total(
    result: &[AxisChild],
    reopened: usize,
    length: f32,
    case: &str,
) {
    assert!(
        !result[reopened].collapsed,
        "{case}: child {reopened} should reopen when donors have exact minimum room"
    );
    let (laid_out, missing) = child_lengths(result, length);
    assert!(
        missing <= 1e-3,
        "{case}: reopening with exact room must not overflow (missing={missing})"
    );
    let total: f32 = laid_out.iter().sum();
    assert!(
        (total - length).abs() <= 1e-3,
        "{case}: total length {total} must match {length} (lengths={laid_out:?})"
    );
    for (index, (child, actual)) in result.iter().zip(&laid_out).enumerate() {
        if !child.collapsed {
            let min = f32::from(child.min);
            assert!(
                *actual >= min - 1e-4,
                "{case}: child {index} length {actual} fell below minimum {min} (lengths={laid_out:?})"
            );
        }
    }
}

#[test]
fn reopening_succeeds_with_exact_room_from_single_fractional_donor() {
    // 240.3 + 80.0 + 80.0 = 400.3, so the single flexible donor has exact
    // minimum room (160.0 - 80.0 = 80.0), which f32 subtraction rounds to
    // 79.999985 < 80.0.
    let forward_start = [
        AxisChild {
            size: AxisSize::Fixed(px(120.)),
            min: px(80.),
            collapsed: true,
        },
        AxisChild {
            size: AxisSize::Flex(1.),
            min: px(80.),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Fixed(px(240.3)),
            min: px(240.3),
            collapsed: false,
        },
    ];
    let forward = preview_resize(&forward_start, 0, Some((0, true)), 400.3, 80., |_| true);
    assert_reopen_preserves_minima_and_total(&forward, 0, 400.3, "single-donor forward");

    let backward_start = [
        AxisChild {
            size: AxisSize::Fixed(px(240.3)),
            min: px(240.3),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Flex(1.),
            min: px(80.),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Fixed(px(120.)),
            min: px(80.),
            collapsed: true,
        },
    ];
    let backward = preview_resize(
        &backward_start,
        1,
        Some((2, false)),
        400.3,
        400.3 - 80.,
        |_| true,
    );
    assert_reopen_preserves_minima_and_total(&backward, 2, 400.3, "single-donor backward");

    // Genuine lack of room must still refuse reopening.
    let too_tight = preview_resize(&forward_start, 0, Some((0, true)), 399.3, 80., |_| true);
    assert_eq!(too_tight, forward_start);
}

#[test]
fn reopening_succeeds_with_exact_room_across_multiple_fractional_donors() {
    // 4 * 80.0 = 320.0 across three equal Flex(1.) donors: each gets
    // 320.0 / 3.0 = 106.666664_f32 and donates 26.666664_f32, summing to
    // 79.99999_f32 < 80.0.
    let three_donors_forward = [
        AxisChild {
            size: AxisSize::Fixed(px(120.)),
            min: px(80.),
            collapsed: true,
        },
        AxisChild {
            size: AxisSize::Flex(1.),
            min: px(80.),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Flex(1.),
            min: px(80.),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Flex(1.),
            min: px(80.),
            collapsed: false,
        },
    ];
    let reopened = preview_resize(&three_donors_forward, 0, Some((0, true)), 320., 80., |_| {
        true
    });
    assert_reopen_preserves_minima_and_total(&reopened, 0, 320., "three-donor forward");

    let three_donors_backward = [
        AxisChild {
            size: AxisSize::Flex(1.),
            min: px(80.),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Flex(1.),
            min: px(80.),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Flex(1.),
            min: px(80.),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Fixed(px(120.)),
            min: px(80.),
            collapsed: true,
        },
    ];
    let reopened_back = preview_resize(
        &three_donors_backward,
        2,
        Some((3, false)),
        320.,
        240.,
        |_| true,
    );
    assert_reopen_preserves_minima_and_total(&reopened_back, 3, 320., "three-donor backward");

    // Genuine lack of room must still refuse reopening.
    let too_tight = preview_resize(&three_donors_forward, 0, Some((0, true)), 319., 80., |_| {
        true
    });
    assert_eq!(too_tight, three_donors_forward);

    // Unequal fractional weights: 3 * 80.0 = 240.0 split 3:4 across two donors
    // (102.85714 + 137.14285 -> donated sum 79.99999_f32 < 80.0).
    let unequal_donors = [
        AxisChild {
            size: AxisSize::Fixed(px(120.)),
            min: px(80.),
            collapsed: true,
        },
        AxisChild {
            size: AxisSize::Flex(3.),
            min: px(80.),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Flex(4.),
            min: px(80.),
            collapsed: false,
        },
    ];
    let reopened_unequal = preview_resize(&unequal_donors, 0, Some((0, true)), 240., 80., |_| true);
    assert_reopen_preserves_minima_and_total(&reopened_unequal, 0, 240., "unequal two-donor");

    let too_tight_unequal =
        preview_resize(&unequal_donors, 0, Some((0, true)), 239., 80., |_| true);
    assert_eq!(too_tight_unequal, unequal_donors);
}

fn assert_reopen_refused_and_within_budget(
    start: &[AxisChild],
    result: &[AxisChild],
    reopened: usize,
    length: f32,
    case: &str,
) {
    let (laid_out, missing) = child_lengths(result, length);
    let total: f32 = laid_out.iter().sum();
    assert!(
        result[reopened].collapsed,
        "{case}: child {reopened} must stay collapsed when donors lack room \
         (result={result:?}, lengths={laid_out:?}, missing={missing}, total={total}, length={length})"
    );
    assert_eq!(
        result, start,
        "{case}: refused reopen must leave all children unchanged"
    );
    assert_eq!(
        missing, 0.,
        "{case}: layout must not overflow total length (missing={missing}, lengths={laid_out:?})"
    );
    assert!(
        total <= length,
        "{case}: laid-out sum {total} must not exceed total length {length} (lengths={laid_out:?})"
    );
    for (index, (child, actual)) in result.iter().zip(&laid_out).enumerate() {
        if !child.collapsed {
            let min = f32::from(child.min);
            assert!(
                *actual >= min,
                "{case}: donor {index} length {actual} fell below minimum {min} (lengths={laid_out:?})"
            );
        }
    }
}

#[test]
fn reopening_refuses_when_large_unrelated_child_masks_donor_deficit() {
    // Reviewer's case: only 64 px can be donated by the second child (144 - 80),
    // while the third child is pinned at its 100_000_000 px minimum. Total length
    // is exact in f32 (100_000_144). Reopening forward to 80 px is 16 px short
    // and must be refused rather than exceeding the axis total.
    let total = 100_000_144.;
    let forward_start = [
        AxisChild {
            size: AxisSize::Fixed(px(80.)),
            min: px(80.),
            collapsed: true,
        },
        AxisChild {
            size: AxisSize::Fixed(px(144.)),
            min: px(80.),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Fixed(px(100_000_000.)),
            min: px(100_000_000.),
            collapsed: false,
        },
    ];
    let forward = preview_resize(&forward_start, 0, Some((0, true)), total, 80., |_| true);
    assert_reopen_refused_and_within_budget(
        &forward_start,
        &forward,
        0,
        total,
        "large unrelated child forward (16 px deficit)",
    );

    // Same 16 px deficit when reopening backward.
    let backward_start = [
        AxisChild {
            size: AxisSize::Fixed(px(100_000_000.)),
            min: px(100_000_000.),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Fixed(px(144.)),
            min: px(80.),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Fixed(px(80.)),
            min: px(80.),
            collapsed: true,
        },
    ];
    let backward = preview_resize(
        &backward_start,
        1,
        Some((2, false)),
        total,
        total - 80.,
        |_| true,
    );
    assert_reopen_refused_and_within_budget(
        &backward_start,
        &backward,
        2,
        total,
        "large unrelated child backward (16 px deficit)",
    );

    // Same 16 px deficit with a flexible donor beside the pinned giant child.
    let flex_donor_start = [
        AxisChild {
            size: AxisSize::Fixed(px(80.)),
            min: px(80.),
            collapsed: true,
        },
        AxisChild {
            size: AxisSize::Flex(1.),
            min: px(80.),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Fixed(px(100_000_000.)),
            min: px(100_000_000.),
            collapsed: false,
        },
    ];
    let flex_donor = preview_resize(&flex_donor_start, 0, Some((0, true)), total, 80., |_| true);
    assert_reopen_refused_and_within_budget(
        &flex_donor_start,
        &flex_donor,
        0,
        total,
        "large unrelated child with flex donor (16 px deficit)",
    );
}

#[test]
fn reopening_refuses_small_representable_deficits_with_large_unrelated_child() {
    // Small representable deficits with a large unrelated child (each total is exact in f32).
    for (case, donor_size, unrelated_size) in [
        (
            "0.25 px deficit with 1_000_000 unrelated child",
            159.75,
            1_000_000.,
        ),
        (
            "0.03125 px deficit with 100_000 unrelated child",
            159.96875,
            100_000.,
        ),
    ] {
        let total = unrelated_size + donor_size;
        assert_eq!(total - unrelated_size, donor_size);
        let start = [
            AxisChild {
                size: AxisSize::Fixed(px(80.)),
                min: px(80.),
                collapsed: true,
            },
            AxisChild {
                size: AxisSize::Fixed(px(donor_size)),
                min: px(80.),
                collapsed: false,
            },
            AxisChild {
                size: AxisSize::Fixed(px(unrelated_size)),
                min: px(unrelated_size),
                collapsed: false,
            },
        ];
        let result = preview_resize(&start, 0, Some((0, true)), total, 80., |_| true);
        assert_reopen_refused_and_within_budget(&start, &result, 0, total, case);
    }
}

#[test]
fn reopening_refuses_small_representable_deficits() {
    // Small representable deficits on a normal-sized axis with a single fixed donor.
    for (case, donor_size) in [
        ("0.25 px fixed donor deficit", 159.75),
        ("0.01 px fixed donor deficit", 159.99),
        ("2^-6 px fixed donor deficit", 160. - 1. / 64.),
    ] {
        let start = [
            AxisChild {
                size: AxisSize::Fixed(px(80.)),
                min: px(80.),
                collapsed: true,
            },
            AxisChild {
                size: AxisSize::Fixed(px(donor_size)),
                min: px(80.),
                collapsed: false,
            },
        ];
        let result = preview_resize(&start, 0, Some((0, true)), donor_size, 80., |_| true);
        assert_reopen_refused_and_within_budget(&start, &result, 0, donor_size, case);
    }

    // Small representable deficits across multiple flexible donors.
    for (case, total) in [
        ("0.25 px two-flex donor deficit", 239.75),
        ("0.01 px two-flex donor deficit", 239.99),
        ("2^-6 px two-flex donor deficit", 240. - 1. / 64.),
    ] {
        let start = [
            AxisChild {
                size: AxisSize::Fixed(px(80.)),
                min: px(80.),
                collapsed: true,
            },
            AxisChild {
                size: AxisSize::Flex(1.),
                min: px(80.),
                collapsed: false,
            },
            AxisChild {
                size: AxisSize::Flex(1.),
                min: px(80.),
                collapsed: false,
            },
        ];
        let result = preview_resize(&start, 0, Some((0, true)), total, 80., |_| true);
        assert_reopen_refused_and_within_budget(&start, &result, 0, total, case);
    }
}

#[test]
fn reopen_tolerance_boundary() {
    // Both deficits are exact binary fractions; the tolerance is absolute,
    // including beside a large flex child that cannot donate any room.
    for pinned_min in [None, Some(65_536.)] {
        for (deficit, should_reopen) in [(1. / 256., true), (1. / 256. + 1. / 1024., false)] {
            let hidden_min = 80. + deficit;
            let length = 144. + pinned_min.unwrap_or(0.);
            for value in [deficit, hidden_min, length] {
                assert_eq!(f64::from(value as f32), value);
            }
            assert_eq!(hidden_min - (144. - 64.), deficit);

            for forward in [true, false] {
                let mut start = vec![
                    AxisChild {
                        size: AxisSize::Fixed(px(hidden_min as f32)),
                        min: px(hidden_min as f32),
                        collapsed: true,
                    },
                    AxisChild {
                        size: AxisSize::Fixed(px(144.)),
                        min: px(64.),
                        collapsed: false,
                    },
                ];
                if let Some(minimum) = pinned_min {
                    start.push(AxisChild {
                        size: AxisSize::Flex(1.),
                        min: px(minimum as f32),
                        collapsed: false,
                    });
                    let (before, _) = child_lengths(&start, length as f32);
                    assert_eq!(f64::from(before[2]), minimum);
                }
                let (handle, reopened, target) = if forward {
                    (0, 0, hidden_min as f32)
                } else {
                    start.reverse();
                    (
                        start.len() - 2,
                        start.len() - 1,
                        (length - hidden_min) as f32,
                    )
                };
                let case = format!("deficit={deficit}, pinned={pinned_min:?}, forward={forward}");
                let result = preview_resize(
                    &start,
                    handle,
                    Some((reopened, forward)),
                    length as f32,
                    target,
                    |_| true,
                );
                if should_reopen {
                    assert!(!result[reopened].collapsed, "{case}: must reopen");
                    let (resolved, _) = child_lengths(&result, length as f32);
                    let total: f64 = resolved.iter().copied().map(f64::from).sum();
                    assert!(total - length <= 1. / 256., "{case}: {resolved:?}");
                    for (child, actual) in result.iter().zip(&resolved) {
                        assert!(
                            f64::from(f32::from(child.min)) - f64::from(*actual) <= 1. / 256.,
                            "{case}: {resolved:?}"
                        );
                    }
                } else {
                    assert_eq!(result, start, "{case}: must refuse");
                }
            }
        }
    }
}

fn assert_exact_room_reopen(
    result: &[AxisChild],
    reopened: usize,
    length: f32,
    expected: &[f32],
    case: &str,
) {
    assert!(
        !result[reopened].collapsed,
        "{case}: child {reopened} should reopen when donors have exact minimum room (result={result:?})"
    );
    let (laid_out, _) = child_lengths(result, length);
    let total: f32 = laid_out.iter().sum();
    assert!(
        (total - length).abs() <= 1e-3,
        "{case}: total length {total} must match {length} within tolerance (lengths={laid_out:?})"
    );
    for (index, (child, actual)) in result.iter().zip(&laid_out).enumerate() {
        if !child.collapsed {
            let min = f32::from(child.min);
            assert!(
                *actual >= min,
                "{case}: child {index} length {actual} fell below minimum {min} (lengths={laid_out:?})"
            );
        }
    }
    assert_eq!(
        laid_out.len(),
        expected.len(),
        "{case}: length count mismatch (lengths={laid_out:?}, expected={expected:?})"
    );
    for (index, (actual, want)) in laid_out.iter().zip(expected).enumerate() {
        assert!(
            (actual - want).abs() <= 1e-3,
            "{case}: child {index} length {actual} differed from expected {want} (lengths={laid_out:?})"
        );
    }
}

#[test]
fn reopening_succeeds_with_exact_room_when_share_conversion_rounds_up() {
    // Minima sum to 80 + 131 + 92 + 53 = 356 exactly; share conversion rounding
    // must not cause exact-room reopening to be refused.
    let forward_start = [
        AxisChild {
            size: AxisSize::Fixed(px(80.)),
            min: px(80.),
            collapsed: true,
        },
        AxisChild {
            size: AxisSize::Flex(5.),
            min: px(131.),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Flex(9.),
            min: px(92.),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Flex(13.),
            min: px(53.),
            collapsed: false,
        },
    ];
    let forward = preview_resize(&forward_start, 0, Some((0, true)), 356., 80., |_| true);
    assert_exact_room_reopen(
        &forward,
        0,
        356.,
        &[80., 131., 92., 53.],
        "exact-room share-conversion forward",
    );

    let backward_start = [
        AxisChild {
            size: AxisSize::Flex(13.),
            min: px(53.),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Flex(9.),
            min: px(92.),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Flex(5.),
            min: px(131.),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Fixed(px(80.)),
            min: px(80.),
            collapsed: true,
        },
    ];
    let backward = preview_resize(
        &backward_start,
        2,
        Some((3, false)),
        356.,
        356. - 80.,
        |_| true,
    );
    assert_exact_room_reopen(
        &backward,
        3,
        356.,
        &[53., 92., 131., 80.],
        "exact-room share-conversion backward",
    );
}

#[test]
fn reopening_succeeds_with_exact_room_when_receiver_accumulation_overshoots() {
    // Minima sum to 80 + 1 + 1 + 1 + 1 = 84 exactly; f32 receiver accumulation
    // slightly overshoots 80 even though the resolved layout fits exactly.
    let forward_start = [
        AxisChild {
            size: AxisSize::Fixed(px(80.)),
            min: px(80.),
            collapsed: true,
        },
        AxisChild {
            size: AxisSize::Flex(11.),
            min: px(1.),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Flex(4.),
            min: px(1.),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Flex(14.),
            min: px(1.),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Flex(7.),
            min: px(1.),
            collapsed: false,
        },
    ];
    let forward = preview_resize(&forward_start, 0, Some((0, true)), 84., 80., |_| true);
    assert_exact_room_reopen(
        &forward,
        0,
        84.,
        &[80., 1., 1., 1., 1.],
        "exact-room receiver-accumulation forward",
    );

    let backward_start = [
        AxisChild {
            size: AxisSize::Flex(7.),
            min: px(1.),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Flex(14.),
            min: px(1.),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Flex(4.),
            min: px(1.),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Flex(11.),
            min: px(1.),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Fixed(px(80.)),
            min: px(80.),
            collapsed: true,
        },
    ];
    let backward = preview_resize(&backward_start, 3, Some((4, false)), 84., 84. - 80., |_| {
        true
    });
    assert_exact_room_reopen(
        &backward,
        4,
        84.,
        &[1., 1., 1., 1., 80.],
        "exact-room receiver-accumulation backward",
    );
}

#[test]
fn reopening_succeeds_with_exact_room_when_donor_layout_lengths_are_inexact() {
    // Minima sum to 8 + 54 + 135 = 197 exactly; donor layout lengths
    // (59.1, 137.9) carry f32 rounding error so transfer deficit exceeds a
    // transfer-only error bound, yet the donors have exact room.
    let forward_start = [
        AxisChild {
            size: AxisSize::Fixed(px(8.)),
            min: px(8.),
            collapsed: true,
        },
        AxisChild {
            size: AxisSize::Flex(6.),
            min: px(54.),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Flex(14.),
            min: px(135.),
            collapsed: false,
        },
    ];
    let forward = preview_resize(&forward_start, 0, Some((0, true)), 197., 8., |_| true);
    assert_exact_room_reopen(
        &forward,
        0,
        197.,
        &[8., 54., 135.],
        "exact-room inexact donor layout lengths forward",
    );
    let (forward_lengths, forward_missing) = child_lengths(&forward, 197.);
    assert_eq!(forward_missing, 0.);
    let forward_total_f64: f64 = forward_lengths.iter().map(|&v| f64::from(v)).sum();
    assert!(
        forward_total_f64 <= f64::from(197.0_f32),
        "exact-room inexact donor layout lengths forward exceeded budget: \
         lengths={forward_lengths:?}, total_f64={forward_total_f64}"
    );

    // Minima sum to 14 + 109 + 7 = 130 exactly when reopening backward.
    let backward_start = [
        AxisChild {
            size: AxisSize::Flex(5.),
            min: px(14.),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Flex(26.),
            min: px(109.),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Fixed(px(7.)),
            min: px(7.),
            collapsed: true,
        },
    ];
    let backward = preview_resize(&backward_start, 1, Some((2, false)), 130., 123., |_| true);
    assert_exact_room_reopen(
        &backward,
        2,
        130.,
        &[14., 109., 7.],
        "exact-room inexact donor layout lengths backward",
    );
    let (backward_lengths, backward_missing) = child_lengths(&backward, 130.);
    assert_eq!(backward_missing, 0.);
    let backward_total_f64: f64 = backward_lengths.iter().map(|&v| f64::from(v)).sum();
    assert!(
        backward_total_f64 <= f64::from(130.0_f32),
        "exact-room inexact donor layout lengths backward exceeded budget: \
         lengths={backward_lengths:?}, total_f64={backward_total_f64}"
    );
}

#[test]
fn reopening_refuses_real_deficit_despite_unrelated_child_or_f32_sum() {
    struct DeficitCase {
        name: &'static str,
        hidden_min: f64,
        donor_size: f64,
        donor_min: f64,
        pinned_size: f64,
        length: f64,
        hidden_by_f32_sum: bool,
    }

    let cases = [
        DeficitCase {
            name: "1024 px deficit at 1.2e9 scale",
            hidden_min: 100_001_024.,
            donor_size: 200_000_000.,
            donor_min: 100_000_000.,
            pinned_size: 1_000_000_000.,
            length: 1_200_000_000.,
            hidden_by_f32_sum: false,
        },
        DeficitCase {
            name: "2^-6 px deficit at normal scale with unrelated child",
            // 80 + 2^-6 = 80.015625 (> 1/256 px deficit), exact in f32 and f64.
            hidden_min: 80. + 1. / 64.,
            donor_size: 160.,
            donor_min: 80.,
            pinned_size: 1024.,
            length: 1184.,
            hidden_by_f32_sum: false,
        },
        DeficitCase {
            name: "2^-6 px deficit hidden by f32 sum with larger unrelated child",
            // 80 + 2^-6 = 80.015625 (> 1/256 px deficit), exact in f32 and f64,
            // while f32 addition with 524_288 rounds the sum back to 524_448.
            hidden_min: 80. + 1. / 64.,
            donor_size: 160.,
            donor_min: 80.,
            pinned_size: 524_288.,
            length: 524_448.,
            hidden_by_f32_sum: true,
        },
    ];

    for case in cases {
        let hidden_min = case.hidden_min as f32;
        let donor_size = case.donor_size as f32;
        let donor_min = case.donor_min as f32;
        let pinned_size = case.pinned_size as f32;
        let length = case.length as f32;

        // Every input must be exactly representable in f32 (round-trips through f64).
        assert_eq!(f64::from(hidden_min), case.hidden_min);
        assert_eq!(f64::from(donor_size), case.donor_size);
        assert_eq!(f64::from(donor_min), case.donor_min);
        assert_eq!(f64::from(pinned_size), case.pinned_size);
        assert_eq!(f64::from(length), case.length);
        // The deficit exists in exact f64 arithmetic and exceeds the fixed tolerance.
        let deficit = case.hidden_min + case.donor_min + case.pinned_size - case.length;
        assert_eq!(f64::from(deficit as f32), deficit);
        assert!(deficit > 1. / 256.);
        if case.hidden_by_f32_sum {
            assert_eq!(hidden_min + donor_min + pinned_size, length);
        }

        let start = [
            AxisChild {
                size: AxisSize::Fixed(px(hidden_min)),
                min: px(hidden_min),
                collapsed: true,
            },
            AxisChild {
                size: AxisSize::Fixed(px(donor_size)),
                min: px(donor_min),
                collapsed: false,
            },
            AxisChild {
                size: AxisSize::Fixed(px(pinned_size)),
                min: px(pinned_size),
                collapsed: false,
            },
        ];
        let result = preview_resize(&start, 0, Some((0, true)), length, hidden_min, |_| true);
        assert_reopen_refused_and_within_budget(&start, &result, 0, length, case.name);
    }
}

#[test]
fn share_out_does_not_exceed_available_budget_when_f32_min_sum_rounds_down() {
    // 80 + 2^-16 = 80.0000152587890625 exactly in both f32 and f64.
    let min0_f64: f64 = 80. + 1. / 65_536.;
    let min0 = min0_f64 as f32;
    assert_eq!(f64::from(min0), min0_f64);
    assert_eq!(f64::from(80.0_f32), 80.0_f64);
    assert_eq!(f64::from(1024.0_f32), 1024.0_f64);
    assert_eq!(f64::from(1184.0_f32), 1184.0_f64);

    let mins = [min0, 80., 1024.];
    let weights = [1., 1., 1.];
    let indices = [0, 1, 2];
    let available = 1184.;
    assert_eq!(mins.iter().sum::<f32>(), available);
    assert!(mins.iter().map(|&min| f64::from(min)).sum::<f64>() > f64::from(available));

    let mut lengths = [0.; 3];
    share_out(&mut lengths, &indices, &weights, &mins, available);
    let total_f64: f64 = lengths.iter().map(|&length| f64::from(length)).sum();
    let overrun_bound: f64 = lengths.iter().map(|&length| ulp(length)).sum();
    assert!(
        total_f64 - f64::from(available) <= overrun_bound,
        "share_out assigned lengths summing to {total_f64} in f64, exceeding available {available} \
         by more than one ULP per assigned length ({overrun_bound}) (lengths={lengths:?})"
    );
    for (index, (&actual, &min)) in lengths.iter().zip(&mins).enumerate() {
        assert!(
            f64::from(actual) >= f64::from(min) - ulp(min),
            "share_out child {index} length {actual} fell below minimum {min} by more than one ULP \
             (lengths={lengths:?})"
        );
    }
}

fn assert_decimal_reopen_within_ulp_rule(
    result: &[AxisChild],
    reopened: usize,
    length: f32,
    expected_mins: &[f32],
    strict_per_child: bool,
    case: &str,
) {
    assert!(
        !result[reopened].collapsed,
        "{case}: child {reopened} should reopen when donors have exact minimum room (result={result:?})"
    );
    let (laid_out, _) = child_lengths(result, length);
    assert_eq!(
        laid_out.len(),
        expected_mins.len(),
        "{case}: length count mismatch (lengths={laid_out:?}, expected={expected_mins:?})"
    );
    let min_ulps: f64 = expected_mins.iter().map(|&min| ulp(min)).sum();
    let resolved_ulps: f64 = laid_out.iter().map(|&len| ulp(len)).sum();
    let total_f64: f64 = laid_out.iter().map(|&len| f64::from(len)).sum();
    let total_bound = if strict_per_child {
        resolved_ulps
    } else {
        min_ulps + resolved_ulps
    };
    assert!(
        (total_f64 - f64::from(length)).abs() <= total_bound,
        "{case}: total length {total_f64} differed from {length} by more than ULP bound {total_bound} \
         (lengths={laid_out:?})"
    );
    for (index, (&actual, &min)) in laid_out.iter().zip(expected_mins).enumerate() {
        if strict_per_child {
            assert!(
                within_one_ulp(actual, min),
                "{case}: child {index} length {actual} differed from minimum {min} by more than one ULP \
                 (lengths={laid_out:?})"
            );
        } else {
            assert!(
                f64::from(actual) >= f64::from(min) - ulp(min),
                "{case}: child {index} length {actual} fell below minimum {min} by more than one ULP \
                 (lengths={laid_out:?})"
            );
            assert!(
                f64::from(actual) <= f64::from(min) + min_ulps + ulp(actual),
                "{case}: child {index} length {actual} exceeded minimum {min} beyond ULP rule \
                 (lengths={laid_out:?})"
            );
        }
    }
}

#[test]
fn reopening_succeeds_with_exact_room_for_decimal_minima() {
    let forward_start = [
        AxisChild {
            size: AxisSize::Fixed(px(100.4)),
            min: px(100.4),
            collapsed: true,
        },
        AxisChild {
            size: AxisSize::Flex(10.),
            min: px(130.2),
            collapsed: false,
        },
    ];
    let forward = preview_resize(&forward_start, 0, Some((0, true)), 230.6, 100.4, |_| true);
    assert_decimal_reopen_within_ulp_rule(
        &forward,
        0,
        230.6,
        &[100.4, 130.2],
        true,
        "decimal minimum forward (100.4 + 130.2)",
    );

    let backward_start = [
        AxisChild {
            size: AxisSize::Flex(10.),
            min: px(130.2),
            collapsed: false,
        },
        AxisChild {
            size: AxisSize::Fixed(px(100.4)),
            min: px(100.4),
            collapsed: true,
        },
    ];
    let backward = preview_resize(
        &backward_start,
        0,
        Some((1, false)),
        230.6,
        230.6 - 100.4,
        |_| true,
    );
    assert_decimal_reopen_within_ulp_rule(
        &backward,
        1,
        230.6,
        &[130.2, 100.4],
        true,
        "decimal minimum backward (130.2 + 100.4)",
    );

    // Deterministic sweep: 6 donor counts * 5 variants * 2 directions = 60 cases.
    let tenths = [1_u32, 2, 3, 4, 6, 7, 8, 9];
    let mut cases_run = 0_usize;
    let mut rounded_up = 0_usize;
    let mut rounded_down = 0_usize;
    for donor_count in 1..=6_usize {
        for variant in 0..5_usize {
            let hidden_whole = 40 + ((donor_count * 29 + variant * 37) % 120) as u32;
            let hidden_frac = tenths[(donor_count + variant * 3) % tenths.len()];
            let hidden_min = ((hidden_whole * 10 + hidden_frac) as f32) / 10.;

            let donors: Vec<(f32, f32)> = (0..donor_count)
                .map(|donor| {
                    let whole =
                        30 + (((donor + 1) * 43 + variant * 31 + donor_count * 17) % 130) as u32;
                    let frac = tenths[(donor * 3 + variant * 5 + donor_count) % tenths.len()];
                    let min = ((whole * 10 + frac) as f32) / 10.;
                    let weight = (1 + ((donor * 7 + variant * 11 + donor_count * 3) % 17)) as f32;
                    (weight, min)
                })
                .collect();

            let exact_sum: f64 =
                f64::from(hidden_min) + donors.iter().map(|&(_, min)| f64::from(min)).sum::<f64>();
            let length = exact_sum as f32;
            if f64::from(length) > exact_sum {
                rounded_up += 1;
            } else if f64::from(length) < exact_sum {
                rounded_down += 1;
            }

            for forward_dir in [true, false] {
                let mut start = Vec::with_capacity(donor_count + 1);
                let mut expected_mins = Vec::with_capacity(donor_count + 1);
                let hidden_child = AxisChild {
                    size: AxisSize::Fixed(px(hidden_min)),
                    min: px(hidden_min),
                    collapsed: true,
                };
                if forward_dir {
                    start.push(hidden_child);
                    expected_mins.push(hidden_min);
                }
                for &(weight, min) in &donors {
                    start.push(AxisChild {
                        size: AxisSize::Flex(weight),
                        min: px(min),
                        collapsed: false,
                    });
                    expected_mins.push(min);
                }
                if !forward_dir {
                    start.push(hidden_child);
                    expected_mins.push(hidden_min);
                }

                let (reopened, handle, target) = if forward_dir {
                    (0, 0, hidden_min)
                } else {
                    (donor_count, donor_count - 1, length - hidden_min)
                };
                let result = preview_resize(
                    &start,
                    handle,
                    Some((reopened, forward_dir)),
                    length,
                    target,
                    |_| true,
                );
                let direction = if forward_dir { "forward" } else { "backward" };
                let label = format!(
                    "decimal sweep donors={donor_count} variant={variant} {direction} length={length}"
                );
                assert_decimal_reopen_within_ulp_rule(
                    &result,
                    reopened,
                    length,
                    &expected_mins,
                    false,
                    &label,
                );
                cases_run += 1;
            }
        }
    }
    assert!(cases_run >= 50);
    assert!(
        rounded_up > 0 && rounded_down > 0,
        "decimal sweep should cover both upward ({rounded_up}) and downward ({rounded_down}) f32 rounding"
    );
}

#[test]
fn cramped_ordinary_layout_keeps_minima() {
    let decimal_sizes = [
        AxisSize::Fixed(px(240.3)),
        AxisSize::Flex(1.),
        AxisSize::Flex(1.),
    ];
    let decimal_mins = [240.3, 80., 80.];
    let (decimal_lengths, _) = layout_sizes(&decimal_sizes, 400.3, &decimal_mins);
    for (index, (&actual, &min)) in decimal_lengths.iter().zip(&decimal_mins).enumerate() {
        assert!(
            within_one_ulp(actual, min),
            "cramped decimal layout child {index} got {actual}, expected {min} within one ULP \
             (lengths={decimal_lengths:?})"
        );
    }

    let huge_sizes = [
        AxisSize::Fixed(px(67_108_864.)),
        AxisSize::Flex(1.),
        AxisSize::Flex(1.),
    ];
    let huge_mins = [67_108_864., 1., 1.];
    let (huge_lengths, _) = layout_sizes(&huge_sizes, 67_108_864., &huge_mins);
    for (index, (&actual, &min)) in huge_lengths.iter().zip(&huge_mins).enumerate() {
        assert!(
            actual > 0.,
            "cramped huge layout squeezed visible child {index} to {actual} \
             (lengths={huge_lengths:?})"
        );
        assert!(
            within_one_ulp(actual, min),
            "cramped huge layout child {index} got {actual}, expected {min} within one ULP \
             (lengths={huge_lengths:?})"
        );
    }
}
