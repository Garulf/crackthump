//! Prints every gun's figures; `cargo test --release --test levels -- --ignored --nocapture`.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use crackthump::arsenal::{GUNS, Gun, Muzzle};
use crackthump::rng::Rng;
use crackthump::{blast, interior};

fn db(wave: &[f32]) -> f64 {
    20.0 * (f64::from(wave.iter().fold(0.0f32, |m, p| m.max(p.abs()))) / 20e-6).log10()
}

fn row(gun: &Gun) -> String {
    let tuned = interior::calibrate(gun.cartridge);
    let start = std::time::Instant::now();
    let stock = blast::fire(gun, gun.muzzle, tuned, false, &mut Rng::new(1));
    let took = start.elapsed();
    let first = blast::fire(gun, Muzzle::Suppressor, tuned, false, &mut Rng::new(1));
    let later = blast::fire(gun, Muzzle::Suppressor, tuned, true, &mut Rng::new(1));
    format!(
        "{:<28} {:>4.0} m/s {:>5.1} dB  suppressed {:>5.1} first, {:>5.1} later  recoil {:>4.1} N s  {:>3}/{:>3} ms wave, {:>4.0} ms to solve",
        gun.model,
        stock.velocity,
        db(&stock.wave),
        db(&first.wave),
        db(&later.wave),
        stock.recoil,
        stock.wave.len() / 96,
        later.wave.len() / 96,
        took.as_secs_f64() * 1e3
    )
}

#[test]
#[ignore = "prints a table and times the solver"]
fn table() {
    let next = AtomicUsize::new(0);
    let rows = Mutex::new(vec![String::new(); GUNS.len()]);
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()) {
            // Relaxed: only hands out numbers; the mutex carries the rows.
            scope.spawn(|| {
                while let Some((i, gun)) =
                    Some(next.fetch_add(1, Ordering::Relaxed)).and_then(|i| Some((i, GUNS.get(i)?)))
                {
                    let row = row(gun);
                    rows.lock().unwrap()[i] = row;
                }
            });
        }
    });
    println!("{}", rows.into_inner().unwrap().join("\n"));
}
