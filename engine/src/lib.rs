//! optic_sim engine: physically based simulation of optical beamlines.
//!
//! * `material`  – dispersion (Sellmeier, Lorentz–Drude metals, …), absorption, thermal data
//! * `spectrum`  – emission spectra, sampling, coherence length
//! * `thinfilm`  – transfer-matrix Fresnel / multilayer coatings
//! * `geometry`  – surface shapes and intersection
//! * `build`     – scene → trace-ready world
//! * `source`    – ray generation (Wigner sampling for laser beams)
//! * `trace`     – non-sequential polarisation ray tracer
//! * `gaussian`  – second-moment beam caustics through the real geometry
//! * `thermal`   – beam-dump heating
//! * `results`   – `simulate()` entry point

pub mod breakdown;
pub mod biref;
pub mod build;
pub mod bvh;
pub mod convert;
pub mod design;
pub mod gaussian;
pub mod ghost;
pub mod import;
pub mod geometry;
pub mod material;
pub mod math;
pub mod mesh;
pub mod nlo;
pub mod paraxial;
mod metal_data;
pub mod results;
pub mod safety;
pub mod scene;
pub mod source;
pub mod spectrum;
pub mod tabcoat;
pub mod thermal;
pub mod thinfilm;
pub mod trace;
pub mod tube;
pub mod wave;

pub use results::{SimResult, simulate, simulate_cancellable};
pub use scene::Scene;
