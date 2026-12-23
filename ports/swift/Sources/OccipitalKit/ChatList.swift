import OccipitalCore

/// One chat as the app holds it, by the rule all of CortexKit's apps share,
/// and the rows it draws of it.
///
/// Open the chat's watch, hand over each answer as it came, and change the
/// rows as the drawing says. A drawing is JSON text; `occipital.h` describes
/// it at `occ_chat_list_take`.
///
/// A list must have one caller at a time, so it is not `Sendable`: keep it
/// inside the one actor that owns the chat.
public final class ChatList {
    /// Which entries the chat shows.
    public enum View: String, Sendable {
        case full, simple

        fileprivate var json: String { "\"\(rawValue)\"" }
    }

    /// Which answer the computer gave.
    public enum Source: Sendable, Equatable {
        /// The first one of a watch.
        case opened
        /// Each one after it.
        case noticed
        /// A read's, with the `openings` of the drawing that was the newest
        /// when it was asked for.
        case read(openings: UInt32)

        fileprivate var json: String {
            switch self {
            case .opened: "\"opened\""
            case .noticed: "\"noticed\""
            case .read(let openings): "{\"read\":\(openings)}"
            }
        }
    }

    private let handle: OpaquePointer

    /// A chat the app holds nothing of, or what `keep` gave earlier. Bytes
    /// that another version of the library wrote read as nothing.
    public init(kept: some Sequence<UInt8> = [], view: View) throws(OccipitalError) {
        var out: OpaquePointer? = nil
        let status = view.json.withCString { view in
            withByteBuffer(kept) { bytes, count in occ_chat_list_new(bytes, count, view, &out) }
        }
        guard status == OCC_OK else {
            throw OccipitalError(status: status, output: nil)
        }
        guard let out else { throw .internal }
        handle = out
    }

    deinit {
        occ_chat_list_free(handle)
    }

    /// Takes an answer in and says which rows became different.
    ///
    /// - Parameter nowMs: a clock that goes on while the device sleeps.
    public func take(_ answer: some Sequence<UInt8>, from source: Source, nowMs: UInt64) throws(OccipitalError) -> String {
        try source.json.withCString { source in
            withByteBuffer(answer) { bytes, count in
                call { occ_chat_list_take(handle, source, bytes, count, nowMs, $0) }
            }
        }.get()
    }

    /// Draws the chat in `view`: once after making the list, for what was
    /// kept, and when the view changes.
    public func show(_ view: View) throws(OccipitalError) -> String {
        try view.json.withCString { view in
            call { occ_chat_list_show(handle, view, $0) }
        }.get()
    }

    /// Lets a stretch go, to save memory: `{"from"?, "before"?}`, places as
    /// the drawing's runs name them.
    public func letGo(_ stretch: String) throws(OccipitalError) -> String {
        try stretch.withCString { stretch in
            call { occ_chat_list_let_go(handle, stretch, $0) }
        }.get()
    }

    /// What to keep on disk: the newest entries that fit. Empty when there is
    /// nothing to keep.
    public func keep(mostEntries: Int, mostBytes: Int) throws(OccipitalError) -> String {
        try call { occ_chat_list_keep(handle, mostEntries, mostBytes, $0) }.get()
    }

    /// Whether the watch has been silent for too long and has to be opened
    /// again.
    public func isSilent(nowMs: UInt64) -> Bool {
        var out: Int32 = 0
        return occ_chat_list_is_silent(handle, nowMs, &out) == OCC_OK && out == 1
    }
}
