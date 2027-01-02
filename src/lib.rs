//! Gunshots computed from the gun: the powder gas in the barrel, the muzzle
//! blast, the bullet's shock wave, the moving parts, and the way all of it
//! takes through the world to the listener. No recording is played or
//! consulted; every number is a dimension, a material or a published test.

pub mod acoustics;
pub mod action;
pub mod air;
pub mod arsenal;
pub mod blast;
pub mod cartridge;
mod ears;
pub mod flight;
mod fresnel;
pub mod gas;
pub mod head;
pub mod interior;
mod map;
pub mod mixer;
pub mod pace;
pub mod rng;
pub mod room;
pub mod scene;
pub mod search;
pub mod shockwave;
mod taps;
pub mod vehicles;
