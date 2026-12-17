import OccipitalCore

extension Occipital {
    /// The level table both apps read: its kinds, its levels with each
    /// kind's settings, how each level draws its stretches, and the level a
    /// new chat opens with, as JSON text.
    public static func chatLevels() throws(OccipitalError) -> String {
        try call { occ_chat_levels($0) }.get()
    }

    /// The items of one row, which a chat is folded from.
    ///
    /// - Parameters:
    ///   - row: the row as Chat Views serves it, as JSON text, with
    ///     `"turnFinal": true` when Chat Views' `turnEnds` names it.
    ///   - facts: `{"turnSaid"?: Bool, "answersAsk"?: true}`: the row's
    ///     entry in Chat Views' `turnSaid` map (absent while undecided), and
    ///     the row is a wake whose record holds the person's answer to an ask.
    /// - Returns: the items, as a JSON list. Keep them with the row.
    public static func chatItems(row: String, facts: String) throws(OccipitalError) -> String {
        try withCStrings(row, facts) { row, facts in
            call { occ_chat_items(row, facts, $0) }
        }.get()
    }

    /// A call's words: what it did, what it does while it runs, what it acts
    /// on and what kind of work it counts as.
    ///
    /// - Parameter request: `{"tool", "summary"?, "record"?, "start"?}`, the
    ///   view's `summary` as `display.views` serves it and the call's record
    ///   or start record as `session.tool_records` does.
    public static func chatCallWords(_ request: String) throws(OccipitalError) -> String {
        try request.withCString { request in
            call { occ_chat_call_words(request, $0) }
        }.get()
    }

    /// The moving line: what the agent does now.
    ///
    /// - Parameter words: the running call's words, or the JSON text `null`
    ///   while no call runs.
    /// - Returns: `{"now", "what"?}`.
    public static func chatMovingLine(_ words: String) throws(OccipitalError) -> String {
        try words.withCString { words in
            call { occ_chat_moving_line(words, $0) }
        }.get()
    }

    /// Which `say` messages show no quote: one that quotes the person's
    /// latest message before it, unless several messages quote that one.
    /// Call it again when a stored `say` message or its record arrives, or an
    /// older page joins.
    ///
    /// - Parameter messages: the messages held, in chat order,
    ///   `[{"id", "person"?, "messageId"?, "quotes"?}]`.
    /// - Returns: the hidden messages' ids as a JSON list.
    public static func chatHiddenQuotes(_ messages: String) throws(OccipitalError) -> String {
        try messages.withCString { messages in
            call { occ_chat_hidden_quotes(messages, $0) }
        }.get()
    }
}

/// One chat's items, its calls' words and its settings, folded into what the
/// chat draws. Each change answers only the entries from the earliest one
/// that changed.
///
/// A fold must have one caller at a time, so it is not `Sendable`: keep it
/// inside the one actor that owns the chat.
public final class ChatFold {
    private let handle: OpaquePointer

    /// An empty chat under `settings`, `{"kinds", "stretches"}`.
    public init(settings: String) throws(OccipitalError) {
        var out: OpaquePointer? = nil
        let status = settings.withCString { settings in
            occ_chat_fold_new(settings, &out)
        }
        guard status == OCC_OK else {
            throw OccipitalError(status: status, output: nil)
        }
        guard let out else { throw .internal }
        handle = out
    }

    deinit {
        occ_chat_fold_free(handle)
    }

    /// Applies a change, as `occipital.h` describes it, and answers
    /// `{"from", "entries", "renamed"?}`: the entries from `from` on replace
    /// the app's entries from that position.
    public func update(_ change: String) throws(OccipitalError) -> String {
        try change.withCString { change in
            call { occ_chat_fold_update(handle, change, $0) }
        }.get()
    }
}
