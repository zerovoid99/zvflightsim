//! Safe wrapper over JSBSim's `FGFDMExec`.
//!
//! JSBSim is licensed LGPL-2.1. It is linked statically for development; a
//! closed-source release must either link it dynamically or ship the object
//! files so users can relink.

use std::ffi::{CStr, CString, c_char, c_int};
use std::fmt;
use std::path::Path;

#[repr(C)]
struct RawExec {
    _private: [u8; 0],
}

unsafe extern "C" {
    fn zvjsb_last_error() -> *const c_char;
    fn zvjsb_new(root_dir: *const c_char) -> *mut RawExec;
    fn zvjsb_free(fdm: *mut RawExec);
    fn zvjsb_load_model(fdm: *mut RawExec, model: *const c_char) -> c_int;
    fn zvjsb_set_dt(fdm: *mut RawExec, dt: f64);
    fn zvjsb_run_ic(fdm: *mut RawExec) -> c_int;
    fn zvjsb_run(fdm: *mut RawExec) -> c_int;
    fn zvjsb_trim(fdm: *mut RawExec, mode: c_int) -> c_int;
    fn zvjsb_get(fdm: *mut RawExec, name: *const c_char) -> f64;
    fn zvjsb_set(fdm: *mut RawExec, name: *const c_char, value: f64);
    fn zvjsb_has_property(fdm: *mut RawExec, name: *const c_char) -> c_int;
    fn zvjsb_sim_time(fdm: *mut RawExec) -> f64;
}

#[derive(Debug, Clone)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "JSBSim: {}", self.0)
    }
}

impl std::error::Error for Error {}

fn last_error() -> Error {
    // SAFETY: the shim always returns a valid NUL-terminated thread-local string.
    let msg = unsafe { CStr::from_ptr(zvjsb_last_error()) };
    Error(msg.to_string_lossy().into_owned())
}

fn cstr(s: &str) -> CString {
    CString::new(s).expect("property names must not contain NUL")
}

/// JSBSim trim modes (`JSBSim::TrimMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum TrimMode {
    Longitudinal = 0,
    Full = 1,
    Ground = 2,
}

/// One JSBSim simulation instance. Not thread-safe: keep it on one thread.
pub struct FdmExec {
    raw: *mut RawExec,
}

// The executive can be moved between threads, it just must not be shared.
unsafe impl Send for FdmExec {}

impl FdmExec {
    /// `root` must contain `aircraft/`, `engine/` and `systems/`.
    pub fn new(root: &Path) -> Result<Self, Error> {
        let root = cstr(&root.to_string_lossy());
        // SAFETY: valid C string; ownership of the returned pointer moves to Self.
        let raw = unsafe { zvjsb_new(root.as_ptr()) };
        if raw.is_null() {
            return Err(last_error());
        }
        Ok(Self { raw })
    }

    pub fn load_model(&mut self, name: &str) -> Result<(), Error> {
        let name = cstr(name);
        match unsafe { zvjsb_load_model(self.raw, name.as_ptr()) } {
            0 => Ok(()),
            _ => Err(last_error()),
        }
    }

    pub fn set_dt(&mut self, dt: f64) {
        unsafe { zvjsb_set_dt(self.raw, dt) }
    }

    pub fn run_ic(&mut self) -> Result<(), Error> {
        match unsafe { zvjsb_run_ic(self.raw) } {
            0 => Ok(()),
            _ => Err(last_error()),
        }
    }

    pub fn run(&mut self) -> Result<(), Error> {
        match unsafe { zvjsb_run(self.raw) } {
            0 => Ok(()),
            _ => Err(last_error()),
        }
    }

    pub fn trim(&mut self, mode: TrimMode) -> Result<(), Error> {
        match unsafe { zvjsb_trim(self.raw, mode as c_int) } {
            0 => Ok(()),
            _ => Err(last_error()),
        }
    }

    pub fn get(&self, property: &str) -> f64 {
        let p = cstr(property);
        unsafe { zvjsb_get(self.raw, p.as_ptr()) }
    }

    pub fn set(&mut self, property: &str, value: f64) {
        let p = cstr(property);
        unsafe { zvjsb_set(self.raw, p.as_ptr(), value) }
    }

    pub fn has_property(&self, property: &str) -> bool {
        let p = cstr(property);
        unsafe { zvjsb_has_property(self.raw, p.as_ptr()) != 0 }
    }

    pub fn sim_time(&self) -> f64 {
        unsafe { zvjsb_sim_time(self.raw) }
    }
}

impl Drop for FdmExec {
    fn drop(&mut self) {
        unsafe { zvjsb_free(self.raw) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/jsbsim")
    }

    #[test]
    fn c172p_falls_under_gravity() {
        let mut fdm = FdmExec::new(&root()).unwrap();
        fdm.load_model("c172p").unwrap();
        fdm.set_dt(1.0 / 120.0);
        fdm.set("ic/lat-geod-deg", -6.27);
        fdm.set("ic/long-gc-deg", 106.89);
        fdm.set("ic/h-sl-ft", 5000.0);
        fdm.set("ic/vc-kts", 0.0);
        fdm.set("ic/psi-true-deg", 60.0);
        fdm.run_ic().unwrap();
        let h0 = fdm.get("position/h-sl-ft");
        for _ in 0..240 {
            fdm.run().unwrap();
        }
        assert!((fdm.sim_time() - 2.0).abs() < 1e-6);
        assert!(fdm.get("position/h-sl-ft") < h0, "no airspeed, should drop");
        assert!(fdm.has_property("velocities/vc-kts"));
        assert!(!fdm.has_property("nonexistent/property"));
    }

    /// Runs 1.5 s of free flight with one control held and returns a property.
    fn fly_with(control: &str, value: f64, out: &str) -> f64 {
        let mut fdm = FdmExec::new(&root()).unwrap();
        fdm.load_model("c172p").unwrap();
        fdm.set_dt(1.0 / 120.0);
        fdm.set("ic/lat-geod-deg", -6.27);
        fdm.set("ic/long-gc-deg", 106.89);
        fdm.set("ic/h-sl-ft", 4000.0);
        fdm.set("ic/vc-kts", 100.0);
        fdm.set("ic/psi-true-deg", 0.0);
        fdm.run_ic().unwrap();
        fdm.set(control, value);
        for _ in 0..180 {
            fdm.run().unwrap();
        }
        fdm.get(out)
    }

    /// Pins the sign conventions the input layer relies on.
    #[test]
    fn control_sign_conventions() {
        let base_phi = fly_with("fcs/aileron-cmd-norm", 0.0, "attitude/phi-rad");
        let base_theta = fly_with("fcs/elevator-cmd-norm", 0.0, "attitude/theta-rad");
        let base_r = fly_with("fcs/rudder-cmd-norm", 0.0, "velocities/r-rad_sec");
        assert!(fly_with("fcs/aileron-cmd-norm", 1.0, "attitude/phi-rad") > base_phi, "+aileron rolls right");
        assert!(fly_with("fcs/elevator-cmd-norm", 1.0, "attitude/theta-rad") < base_theta, "+elevator pitches nose down");
        let r = fly_with("fcs/rudder-cmd-norm", 1.0, "velocities/r-rad_sec");
        assert!(r > base_r, "+rudder yaws nose right");
    }
}
