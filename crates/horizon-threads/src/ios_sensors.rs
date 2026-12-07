//! iOS: how hot the phone runs (`NSProcessInfo.thermalState`, for the game's Heat Guard) and how
//! fast it turns (Core Motion's gyroscope, for Gyro Aim), which the game crates, which forbid
//! unsafe code, can't read themselves. Neither asks the player for permission.

use objc2::encode::{Encode, Encoding};
use objc2::rc::autoreleasepool;
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{class, msg_send};
use std::cell::Cell;

// Core Motion is linked only through this: its classes are looked up by name below.
#[link(name = "CoreMotion", kind = "framework")]
unsafe extern "C" {
    static CMErrorDomain: *const AnyObject;
}

/// How hot the phone is, as iOS reports it (`NSProcessInfoThermalState`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Thermal {
    Nominal,
    Fair,
    /// iOS lowers the chips' clocks; apps should do less.
    Serious,
    /// Close to iOS stepping in; apps should do as little as they can.
    Critical,
}

/// The phone's thermal state now. Any thread.
pub fn thermal() -> Thermal {
    // SAFETY: Foundation's documented class method and property; `thermalState` is an
    // `NSInteger` enum.
    let state: isize = unsafe {
        let info: *mut AnyObject = msg_send![class!(NSProcessInfo), processInfo];
        if info.is_null() {
            return Thermal::Nominal;
        }
        msg_send![info, thermalState]
    };
    match state {
        3.. => Thermal::Critical,
        2 => Thermal::Serious,
        1 => Thermal::Fair,
        _ => Thermal::Nominal,
    }
}

/// `CMRotationRate`: radians a second about the device's x (right in portrait), y (up in
/// portrait) and z (out of the screen) axes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct RotationRate {
    x: f64,
    y: f64,
    z: f64,
}

// SAFETY: the layout of `CMRotationRate`, an unnamed struct of three `double`s.
unsafe impl Encode for RotationRate {
    const ENCODING: Encoding =
        Encoding::Struct("?", &[f64::ENCODING, f64::ENCODING, f64::ENCODING]);
}

thread_local! {
    /// The motion manager while the gyroscope is on: one for the app, on the main thread.
    static MANAGER: Cell<*mut AnyObject> = const { Cell::new(std::ptr::null_mut()) };
}

/// Starts or stops the gyroscope's updates (bias-corrected device motion, 60 a second). Call it
/// on the main thread; turning it on twice is one start. Why it couldn't start, if it couldn't.
pub fn gyro(on: bool) -> Result<(), &'static str> {
    MANAGER.with(|manager| {
        let current = manager.get();
        // SAFETY: Core Motion's documented class, initialiser and methods with the argument types
        // they take, on the main thread. The manager made here is owned (`new`) and released once
        // when the gyroscope is turned off.
        unsafe {
            if on && current.is_null() {
                // Keeps the framework's symbol, and so the framework, in the binary.
                let _ = std::ptr::read_volatile(&raw const CMErrorDomain);
                let Some(class) = AnyClass::get(c"CMMotionManager") else {
                    return Err("Core Motion has no CMMotionManager");
                };
                let made: *mut AnyObject = msg_send![class, new];
                if made.is_null() {
                    return Err("the motion manager could not be made");
                }
                let available: bool = msg_send![made, isDeviceMotionAvailable];
                if !available {
                    let _: () = msg_send![made, release];
                    return Err("this device has no gyroscope");
                }
                let _: () = msg_send![made, setDeviceMotionUpdateInterval: 1.0f64 / 60.0];
                let _: () = msg_send![made, startDeviceMotionUpdates];
                manager.set(made);
            } else if !on && !current.is_null() {
                let _: () = msg_send![current, stopDeviceMotionUpdates];
                let _: () = msg_send![current, release];
                manager.set(std::ptr::null_mut());
            }
        }
        Ok(())
    })
}

/// The gyroscope's latest rotation rate (radians a second about the device's x, y and z axes),
/// while `gyro(true)` runs and a reading has arrived. Main thread.
pub fn rotation_rate() -> Option<[f64; 3]> {
    MANAGER.with(|manager| {
        let current = manager.get();
        if current.is_null() {
            return None;
        }
        // SAFETY: documented properties of a live manager on the main thread; the motion object is
        // autoreleased and read inside the pool.
        autoreleasepool(|_| unsafe {
            let motion: *mut AnyObject = msg_send![current, deviceMotion];
            if motion.is_null() {
                return None;
            }
            let rate: RotationRate = msg_send![motion, rotationRate];
            Some([rate.x, rate.y, rate.z])
        })
    })
}

/// Which way up the game's window is (`UIInterfaceOrientation`): 3 is landscape with the home
/// side on the right (the phone's top to the left), 4 the other way; 1 and 2 are portrait.
/// `None` when it can't be read. Main thread.
pub fn interface_orientation() -> Option<i64> {
    // SAFETY: UIKit's documented class method and property on the main thread. The status
    // bar's orientation is deprecated for the window scene's, but still answers with the
    // single scene this app has.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(UIApplication), sharedApplication];
        if app.is_null() {
            return None;
        }
        let orientation: isize = msg_send![app, statusBarOrientation];
        (orientation > 0).then_some(orientation as i64)
    }
}
