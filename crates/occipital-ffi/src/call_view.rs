//! What the page of a tool call shows: `occ_call_view`. The builders are
//! cortexkit-occipital-call-view's; this file only hands the JSON through.

use std::ffi::c_char;

use occipital_call_view::GivenCall;
use serde_json::Value;

use crate::boundary::{json_arg, string_entry};
use crate::output::to_json;

/// What to show for the call in `call_json`: its page's parts, that the page
/// of the tool's own module goes first, that something is still being read, or
/// nothing. The crate's readme lists the members of both. Unlike the other
/// envelopes this one is open: a member the library doesn't know, or one of
/// another type, says nothing and is no error.
///
/// # Safety
///
/// `call_json` must be NULL or a NUL-terminated string, and `out` NULL or
/// valid for writing one pointer, both for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn occ_call_view(call_json: *const c_char, out: *mut *mut c_char) -> i32 {
    let body = || {
        // SAFETY: the caller's guarantee is `json_arg`'s.
        let call = unsafe { json_arg::<Value>(call_json)? };
        to_json(&GivenCall::from_value(call).choose())
    };
    // SAFETY: the caller's guarantee about `out` is `string_entry`'s.
    unsafe { string_entry(out, body) }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::ptr;

    use serde_json::Value;

    use super::occ_call_view;
    use crate::status::{OCC_INVALID_ARGUMENT, OCC_OK};
    use crate::testing::{c, call, json};

    /// The crate's own samples, which the apps test their drawing against,
    /// come through the C edge as the crate gives them.
    #[test]
    fn each_sample_call_comes_through_as_the_crate_shows_it() {
        let samples =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../occipital-call-view/tests/calls");
        let mut read = 0;
        for folder in [samples.clone(), samples.join("more")] {
            for file in std::fs::read_dir(folder).unwrap() {
                let path = file.unwrap().path();
                if path.extension().is_none_or(|kind| kind != "json") {
                    continue;
                }
                let sample: Value =
                    serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
                let given = c(&sample["call"].to_string());
                // SAFETY: `given` outlives the call.
                let (status, out) = call(|out| unsafe { occ_call_view(given.as_ptr(), out) });
                assert_eq!(status, OCC_OK, "{path:?}");
                assert_eq!(json(&out.unwrap()), sample["shown"], "{path:?}");
                read += 1;
            }
        }
        assert!(read > 46, "only {read} samples were read");
    }

    #[test]
    fn only_a_text_that_is_no_json_is_refused() {
        let unknown = c(r#"{"tool": "of tomorrow", "status": 5, "later": true}"#);
        // SAFETY: `unknown` outlives the call.
        let (status, out) = call(|out| unsafe { occ_call_view(unknown.as_ptr(), out) });
        assert_eq!(status, OCC_OK);
        assert_eq!(json(&out.unwrap())["show"], "nothing");

        let cut = c(r#"{"tool": "#);
        // SAFETY: as above; NULL is allowed and refused.
        for given in [cut.as_ptr(), ptr::null()] {
            let (status, out) = call(|out| unsafe { occ_call_view(given, out) });
            assert_eq!((status, out), (OCC_INVALID_ARGUMENT, None));
        }
    }
}
