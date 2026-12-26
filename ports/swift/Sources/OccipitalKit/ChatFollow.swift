import OccipitalCore

/// One chat as the app holds and follows it, by the rules all of CortexKit's
/// apps share.
///
/// The app says what happened and does what the answer says: ask the computer,
/// change rows, come back at a certain time. `occipital.h` describes both at
/// `occ_chat_follow_handle`.
///
/// A chat must have one caller at a time, so it is not `Sendable`: keep it
/// inside the one actor that owns it.
public final class ChatFollow {
    /// The most bytes a sent message's whole request body may have, as JSON.
    /// An older Chat Views takes 65,536; a refusal for size names its limit.
    public static let maxSendBytes = Int(OCC_CHAT_MAX_SEND_BYTES)

    private let handle: OpaquePointer

    /// A chat the app holds nothing of, or what `keep` gave earlier. Bytes
    /// that another version of the library wrote read as nothing.
    ///
    /// - Parameters:
    ///   - read: how many entries one answer has at most.
    ///   - ahead: how near the screen's edge may come to what isn't held
    ///     before it is asked for, in entries.
    ///   - held: how many entries stay in memory.
    public init(kept: some Sequence<UInt8> = [], read: Int, ahead: Int, held: Int) throws(OccipitalError) {
        var out: OpaquePointer? = nil
        let status = #"{"read":\#(read),"ahead":\#(ahead),"held":\#(held)}"#.withCString { limits in
            withByteBuffer(kept) { bytes, count in occ_chat_follow_new(bytes, count, limits, &out) }
        }
        guard status == OCC_OK else {
            throw OccipitalError(status: status, output: nil)
        }
        guard let out else { throw .internal }
        handle = out
    }

    deinit {
        occ_chat_follow_free(handle)
    }

    /// Takes in what happened and says what to do, both as JSON text.
    ///
    /// - Parameters:
    ///   - body: what a notice or an answer brought, as it came.
    ///   - nowMs: a clock that goes on while the device sleeps.
    public func handle(_ event: String, body: some Sequence<UInt8> = [], nowMs: UInt64) throws(OccipitalError) -> String {
        try event.withCString { event in
            withByteBuffer(body) { bytes, count in
                call { occ_chat_follow_handle(handle, event, bytes, count, nowMs, $0) }
            }
        }.get()
    }

    /// What to keep on disk: the newest entries that fit. Empty when there is
    /// nothing to keep.
    public func keep(mostEntries: Int, mostBytes: Int) throws(OccipitalError) -> String {
        try call { occ_chat_follow_keep(handle, mostEntries, mostBytes, $0) }.get()
    }
}
