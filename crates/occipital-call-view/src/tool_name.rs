//! The name on a tool call, without what a harness or a rename did to it.

/// Saved calls keep the names that Code Tools and GitHub search had before
/// they were renamed. Reuse their builders for the renamed tools, without
/// changing the name used to request the provider's page or identify the
/// recorded call.
pub fn view_key(tool: &str) -> &str {
    match tool {
        "search" => "aft_search",
        "inspect" => "aft_inspect",
        "zoom" => "aft_zoom",
        "outline" => "aft_outline",
        "callgraph" => "aft_callgraph",
        "conflicts" => "aft_conflicts",
        "delete" => "aft_delete",
        "move" => "aft_move",
        "safety" => "aft_safety",
        "ast_search" => "ast_grep_search",
        "ast_replace" => "ast_grep_replace",
        "github_code_search" => "code_search",
        _ => tool,
    }
}

/// The tool name without the provider prefix a harness can add to it.
pub fn unqualified(tool: &str) -> &str {
    if tool == "aft_bash" {
        return "bash";
    }
    ["mcp__aft__", "aft__", "aft.", "functions."]
        .into_iter()
        .find_map(|prefix| tool.strip_prefix(prefix))
        .unwrap_or(tool)
}

pub fn is_codemode(tool: &str) -> bool {
    unqualified(tool) == "codemode"
}

/// A bare bash name is what older transcripts store for AFT's shell tool.
pub fn is_bash(tool: &str) -> bool {
    unqualified(tool) == "bash"
}

pub fn is_shell_task_tool(tool: &str) -> bool {
    matches!(
        unqualified(tool),
        "bash_status" | "bash_watch" | "bash_kill" | "bash_write"
    )
}
