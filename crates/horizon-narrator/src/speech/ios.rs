//! Ferrite (iOS): AVFoundation's `AVSpeechSynthesizer`, in the voice of the system's language.
//! Vanilla has no narrator for iOS; this one behaves like `NarratorMac`: a message waits for the
//! ones before it (the synthesizer queues its utterances itself), and interrupting cuts off what
//! is being said.
//!
//! The synthesizer lives on the narrator's thread, which turns its run loop over in `idle` as
//! the Mac's does, for what AVFoundation posts to it.

use objc2::msg_send;
use objc2::rc::autoreleasepool;
use objc2::runtime::{AnyClass, AnyObject};
use objc2_foundation::{NSDate, NSDefaultRunLoopMode, NSRunLoop, NSString};

// AVFoundation is linked only through this: its classes are looked up by name below.
#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {
    static AVSpeechUtteranceDefaultSpeechRate: f32;
}

/// `AVSpeechBoundaryImmediate`.
const IMMEDIATE: isize = 0;

pub(super) struct Synthesizer {
    /// Owned (`new`), released on drop.
    synth: *mut AnyObject,
}

impl Synthesizer {
    /// `AVSpeechSynthesizer new`.
    pub(super) fn open() -> Result<Synthesizer, String> {
        // SAFETY: AVFoundation's documented class and initialiser; a nil result is an error.
        unsafe {
            // Keeps the framework's symbol, and so the framework, in the binary.
            let _ = std::ptr::read_volatile(&raw const AVSpeechUtteranceDefaultSpeechRate);
            let class = AnyClass::get(c"AVSpeechSynthesizer")
                .ok_or("AVFoundation has no `AVSpeechSynthesizer`")?;
            let synth: *mut AnyObject = msg_send![class, new];
            if synth.is_null() {
                return Err("Failed to create `AVSpeechSynthesizer`".into());
            }
            Ok(Synthesizer { synth })
        }
    }

    /// `stopSpeakingAtBoundary:`: what is said and what is queued end now.
    fn stop(&self) {
        // SAFETY: a documented method of the live synthesizer, with an `AVSpeechBoundary`.
        let _: bool = unsafe { msg_send![self.synth, stopSpeakingAtBoundary: IMMEDIATE] };
    }
}

impl Drop for Synthesizer {
    fn drop(&mut self) {
        // SAFETY: the synthesizer made in `open`, released once.
        unsafe {
            let _: () = msg_send![self.synth, release];
        }
    }
}

impl super::Speech for Synthesizer {
    /// Interrupting cuts off what is said and what waits; otherwise the message waits its turn.
    fn say(&mut self, message: &str, interrupt: bool, volume: f32) {
        autoreleasepool(|_| {
            if interrupt {
                self.stop();
            }
            let Some(class) = AnyClass::get(c"AVSpeechUtterance") else {
                return;
            };
            let text = NSString::from_str(message);
            // SAFETY: AVFoundation's documented class method, property and method with the
            // argument types they take; the utterance is autoreleased and used inside the pool.
            unsafe {
                let utterance: *mut AnyObject =
                    msg_send![class, speechUtteranceWithString: &*text];
                if utterance.is_null() {
                    return;
                }
                let _: () = msg_send![utterance, setVolume: volume.clamp(0.0, 1.0)];
                let _: () = msg_send![self.synth, speakUtterance: utterance];
            }
        });
    }
    /// Empties the queue and stops what is being said.
    fn clear(&mut self) {
        autoreleasepool(|_| self.stop());
    }
    /// Lets AVFoundation deliver what it posted to this thread's run loop, without waiting.
    fn idle(&mut self) {
        autoreleasepool(|_| {
            // SAFETY: the current thread's run loop, run in the default mode until a date
            // already past: it handles what is ready and returns.
            unsafe {
                NSRunLoop::currentRunLoop()
                    .runMode_beforeDate(NSDefaultRunLoopMode, &NSDate::distantPast());
            }
        });
    }
}
