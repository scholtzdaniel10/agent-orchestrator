//! Legate's code tools for a worker: the `legate-tools` MCP server, opening only the job's folder.

/// The MCP server's name in each CLI's config.
pub const SERVER: &str = "legate-tools";

/// The env var a Codex run reads the server's token from.
pub const CODEX_TOKEN_ENV: &str = "LEGATE_TOOLS_TOKEN";

/// What a worker with the tools is told, once.
pub const NOTE: &str = "Legate's legate-tools MCP server reads code by item instead of whole files: outline(path) lists a file's functions and types with their line ranges, read_symbol(path, name) returns one of them, find_symbol(name) finds where something is defined and references(name) where it is used. Outline a big file before reading it, and read only the items you need.";
