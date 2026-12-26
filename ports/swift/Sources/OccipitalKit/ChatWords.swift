import OccipitalCore

extension Occipital {
    /// The level table both apps read: its kinds, its levels with each
    /// kind's settings, how each level draws its stretches, and the level a
    /// new chat opens with, as JSON text.
    public static func chatLevels() throws(OccipitalError) -> String {
        try call { occ_chat_levels($0) }.get()
    }

    /// A call's words: what it did, what it does while it runs, what it acts
    /// on and what kind of work it counts as.
    ///
    /// - Parameter request: `{"tool", "summary"?, "record"?, "start"?}`, the
    ///   view's `summary` as `display.views` serves it and the call's record
    ///   or start record as the chat list does.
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
