import Foundation
import OccipitalCore

extension Occipital {
    /// What the page of a tool call shows, the same in every app.
    ///
    /// Reading a call with a large output takes a while, so ask off the main
    /// thread.
    ///
    /// - Parameter request: the call and what the app knows of it, as
    ///   `occ_call_view` in the header lists it. A member the library doesn't
    ///   know, or one of another type, says nothing and is no error.
    /// - Returns: `{"show": "view", "view": {"head"?, "action"?, "parts"}}`,
    ///   or `{"show"}` with `"page"`, `"reading"` or `"nothing"`. The readme
    ///   of cortexkit-occipital-call-view lists the parts.
    public static func callView(_ request: String) throws(OccipitalError) -> String {
        try request.withCString { request in
            call { occ_call_view(request, $0) }
        }.get()
    }
}
