#![allow(dead_code)]

use std::fmt::Debug;

#[derive(Clone)]
pub struct Rng(pub u64);

impl Rng {
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn pick(&mut self, len: usize) -> usize {
        (self.next_u64() as usize) % len
    }

    pub fn chance(&mut self, num: usize, den: usize) -> bool {
        self.pick(den) < num
    }
}

pub fn parse_env_u64(name: &str) -> Option<u64> {
    std::env::var(name).ok().map(|raw| {
        if let Some(hex) = raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")) {
            u64::from_str_radix(hex, 16)
                .unwrap_or_else(|e| panic!("invalid hex {name}={raw:?}: {e}"))
        } else {
            raw.parse::<u64>()
                .unwrap_or_else(|e| panic!("invalid {name}={raw:?}: {e}"))
        }
    })
}

pub fn selected_seeds(fixed_seeds: &[u64]) -> Vec<u64> {
    let base_seed = parse_env_u64("YARD_TEST_SEED");
    let count = parse_env_u64("YARD_TEST_ITERATIONS").map(|n| n as usize);
    match (base_seed, count) {
        (Some(seed), Some(n)) => (0..n).map(|i| seed.wrapping_add(i as u64)).collect(),
        (Some(seed), None) => vec![seed],
        (None, Some(n)) => {
            let mut rng = Rng(fixed_seeds[0]);
            (0..n).map(|_| rng.next_u64()).collect()
        }
        (None, None) => fixed_seeds.to_vec(),
    }
}

pub fn format_ops<T: Debug>(ops: &[T]) -> String {
    let mut out = String::new();
    for (i, op) in ops.iter().enumerate() {
        out.push_str(&format!("  [{i}] {op:?}\n"));
    }
    out
}

pub fn minimize_prefix<T>(
    ops: &[T],
    mut run: impl FnMut(&[T]) -> Result<(), String>,
) -> (usize, String) {
    for len in 1..=ops.len() {
        if let Err(err) = run(&ops[..len]) {
            return (len, err);
        }
    }
    (ops.len(), run(ops).unwrap_err())
}
