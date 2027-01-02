//! One shot down a street, written to `one_shot.wav`:
//! `cargo run --release --example one_shot`.

mod wav;

// readme:start
use crackthump::acoustics::{Between, Material, boxed};
use crackthump::arsenal::gun;
use crackthump::interior::calibrate;
use crackthump::mixer::{Mixer, OUTPUT_RATE, Place};
use crackthump::rng::Rng;
use crackthump::scene::{Listener, Round, Shot, Site, compose};

fn main() -> std::io::Result<()> {
    let mut rng = Rng::new(1);

    // Solving the barrel takes a tenth of a second or more. Do it once per gun.
    let rifle = gun("Kalashnikov AKM").unwrap();
    let round = Round::bake(
        rifle,
        rifle.muzzle,
        calibrate(rifle.cartridge),
        false,
        &mut rng,
    );

    // Metres to what is on the right, left, ahead, behind, above and below. None is open.
    let street = boxed(
        [0.0; 3],
        [Some(9.0), Some(13.0), None, Some(70.0), None, Some(1.65)],
        Material::Brick,
        Material::Asphalt,
    );
    let site = Site::new(street);
    let listener = Listener {
        position: [0.0; 3],
        right: [1.0, 0.0, 0.0],
        ahead: [0.0, 1.0, 0.0],
        pace: 1.0,
    };
    let shot = Shot {
        gun: rifle,
        round: &round,
        muzzle: [2.0, 60.0, 0.0],
        aim: [0.0, -1.0, 0.0],
        range: 400.0,
        own: false,
        at: 4800.0,
        around: None,
        flies_over: false,
    };

    let mut mixer = Mixer::new();
    mixer.enter(Place::new(&site.room));
    let mut voices = vec![];
    compose(&shot, &listener, &site, &Between::Nothing, &mut rng, |v| {
        voices.push(v)
    });
    voices.into_iter().for_each(|v| mixer.play(v));

    let mut frames = vec![[0.0f32; 2]; 2 * OUTPUT_RATE as usize];
    frames.chunks_mut(480).for_each(|block| mixer.render(block));
    wav::write("one_shot.wav".as_ref(), &frames)
}
// readme:end
