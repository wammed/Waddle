//! Phase 6 Step 6.3: Explicit Per-Command `argv` Schemas for the Initial `AgentSafe` Allowlist.
//!
//! Enforces `D-A2` / `D-C9` / `D-P0-06`:
//! - `AgentSafe` is strictly limited to commands matching both the `D-P0-06` simple-command
//!   grammar and the explicit per-command `argv` schema defined here.
//! - Any unknown flag, missing required operand (e.g., stdin-blocking `cat` / `head` / `tail`
//!   without file paths), dangerous/external-exec flag, or symlink-dereferencing flag is
//!   rejected from `AgentSafe` (`AgentReview` or `AgentBlock`).
//!
//! Stdin-filter exception (2026-12-22):
//! - For the 5 existing filter commands (`cat`, `head`, `tail`, `wc`, `grep`), omitted file
//!   operands are permitted ONLY in a provable pipe stdin context (`StdinSource::Pipe`, passed
//!   exclusively by `CommandPolicy::evaluate_pipeline_policy` for segments with `idx >= 1`).
//! - In terminal context (Agent routes, standalone commands, pipeline segment `idx == 0`, and
//!   composed-command evaluation), omitted operands remain rejected to prevent stdin hangs.
//! - Explicit stdin operand `-`, unknown flags, and dangerous flags remain rejected in all contexts.

/// Provenance of stdin supplied to argv schema validation.
///
/// `Terminal` is the default and preserves the strict Phase 6 operand checks (preventing
/// stdin-blocking hangs). `Pipe` is passed strictly for Pipeline segments after the first
/// (`idx >= 1`) where upstream stdout feeds stdin linearly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StdinSource {
    Terminal,
    Pipe,
}

/// Explicit schema description for documentation, auditing, and testing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandArgvSchemaDoc {
    pub command: &'static str,
    pub allowed_summary: &'static str,
    pub forbidden_or_review_flags: &'static str,
}

/// Returns the explicit `argv` schema catalog for all 13 initial allowlist commands.
pub const ALLOWLIST_ARGV_SCHEMAS: &[CommandArgvSchemaDoc] = &[
    CommandArgvSchemaDoc {
        command: "ls",
        allowed_summary: "Short flags [aA1lhFdRrtSinp] (combinable), safe long flags (--all, --almost-all, --directory, --human-readable, --recursive, --reverse, --classify, --numeric-uid-gid, --inode, --full-time, --group-directories-first, --color=*, --sort=*, --time-style=*), '--', and 0+ workspace paths",
        forbidden_or_review_flags: "-L/--dereference, -H/--dereference-command-line, --hyperlink*, unknown flags",
    },
    CommandArgvSchemaDoc {
        command: "pwd",
        allowed_summary: "0 args, or 1 flag in [-L, -P, --logical, --physical]",
        forbidden_or_review_flags: "any positional argument or other flag",
    },
    CommandArgvSchemaDoc {
        command: "cat",
        allowed_summary: "Short flags [nbsETvAet] (combinable), safe long flags (--number, --number-nonblank, --squeeze-blank, --show-ends, --show-tabs, --show-nonprinting, --show-all), '--', and >=1 workspace paths (0 file args allowed only in pipe context, idx >= 1)",
        forbidden_or_review_flags: "0 file args in terminal context (stdin hang; pipe context only), '-' in any context, unknown flags",
    },
    CommandArgvSchemaDoc {
        command: "head",
        allowed_summary: "-n/-c <uint>, --lines/--bytes <uint> (or =<uint>), [qvz] / --quiet / --silent / --verbose / --zero-terminated, '--', and >=1 workspace paths (0 file args allowed only in pipe context, idx >= 1)",
        forbidden_or_review_flags: "0 file args in terminal context (stdin hang; pipe context only), '-' in any context, non-numeric counts, unknown flags",
    },
    CommandArgvSchemaDoc {
        command: "tail",
        allowed_summary: "-n/-c <[+]uint>, --lines/--bytes <[+]uint> (or =<[+]uint>), [qvz] / --quiet / --silent / --verbose / --zero-terminated, '--', and >=1 workspace paths (0 file args allowed only in pipe context, idx >= 1)",
        forbidden_or_review_flags: "-f, -F, --follow*, --pid*, --retry, -s/--sleep-interval (streaming/hang), 0 file args in terminal context (pipe context only), '-' in any context, unknown flags",
    },
    CommandArgvSchemaDoc {
        command: "wc",
        allowed_summary: "Short flags [lwcmL] (combinable), long flags (--lines, --words, --bytes, --chars, --max-line-length), '--', and >=1 workspace paths (0 file args allowed only in pipe context, idx >= 1)",
        forbidden_or_review_flags: "--files0-from* (external file-list read), 0 file args in terminal context (pipe context only), '-' in any context, unknown flags",
    },
    CommandArgvSchemaDoc {
        command: "file",
        allowed_summary: "Short flags [bhiN] (combinable), long flags (--brief, --mime, --mime-type, --mime-encoding, --no-dereference, --no-pad), '--', and >=1 workspace paths",
        forbidden_or_review_flags: "-L/--dereference, -f/--files-from, -m/--magic-file, -P/--parameter, -s/--special-files, -z/--uncompress, 0 file args / '-'",
    },
    CommandArgvSchemaDoc {
        command: "stat",
        allowed_summary: "[-t, --terse], '--', and >=1 workspace paths",
        forbidden_or_review_flags: "-L/--dereference, -f/--file-system, -c/--format/--printf, 0 file args / '-'",
    },
    CommandArgvSchemaDoc {
        command: "which",
        allowed_summary: "[-a, --all], '--', and >=1 bare command names [A-Za-z0-9._-]+",
        forbidden_or_review_flags: "--read-alias, --read-functions, path separators '/', 0 command names",
    },
    CommandArgvSchemaDoc {
        command: "rg",
        allowed_summary: "Read-only search flags ([nNHIlcisSFwvquoh0aU], -e/-g/-t/-T/-A/-B/-C/-m/-d/-E + uint/safe long opts), '--', pattern and 0+ workspace paths",
        forbidden_or_review_flags: "--pre*, --pre-glob*, --hostname-bin*, --hyperlink-format*, -L/--follow, -z/--search-zip, -f/--file*, --ignore-file*, unknown flags",
    },
    CommandArgvSchemaDoc {
        command: "grep",
        allowed_summary: "Read-only search flags ([rnHhivwxFEGlcoqsbI], -e/-A/-B/-C/-m, --recursive, --max-count=*, --include=*, --exclude=*, --exclude-dir=*), '--', pattern + paths (or -r with >=1 pos; in pipe context idx >= 1: non-recursive pattern-only or -e/--regexp with 0 file args)",
        forbidden_or_review_flags: "-R/--dereference-recursive, -f/--file*, --exclude-from*, stdin-only without -r in terminal context (0 file args allowed only in pipe context, idx >= 1), '-' in any context, unknown flags",
    },
    CommandArgvSchemaDoc {
        command: "find",
        allowed_summary: "Optional -P, >=1 workspace starting paths, read-only predicates (-name, -iname, -path, -ipath, -wholename, -iwholename, -type, -size, -mtime, -mmin, -ctime, -atime, -perm, -links, -user, -group, -maxdepth, -mindepth, -inum, -depth, -daystart, -empty, -false, -true, -nouser, -nogroup, -readable, -not, -a/-and, -o/-or, -print, -print0)",
        forbidden_or_review_flags: "-delete, -exec*, -ok*, -fls, -fprint* (AgentBlock); -L, -H, -follow (AgentReview); unknown predicates",
    },
    CommandArgvSchemaDoc {
        command: "git",
        allowed_summary: "No pre-subcommand options; read-only subcommands (status, log, diff, show, branch, rev-parse) with strict per-subcommand read-only flags",
        forbidden_or_review_flags: "Pre-subcommand options (-c, --exec-path, -C, etc.); non-readonly subcommands; --ext-diff, --textconv, --output*, -o, --exec*, --upload-pack*, --receive-pack*, --show-signature, --no-index, --resolve-git-dir, --git-path, --sq-quote, branch mutations (-d/-D/-m/-M/-c/-C/-f)",
    },
];

/// Validates `args` against the strict Step 6.3 per-command `argv` schema for `exec_name`.
///
/// Returns `Ok(())` only when all flags, flag values, and operand counts conform to the schema.
/// Returns `Err((reason, pattern))` mapped to `AgentReview` by `CommandPolicy::evaluate_for_agent*`.
pub fn validate_command_argv_schema(
    exec_name: &str,
    args: &[String],
) -> Result<(), (String, &'static str)> {
    validate_command_argv_schema_with_stdin(exec_name, args, StdinSource::Terminal)
}

/// Validates `args` against the per-command `argv` schema using the given `stdin_source`.
///
/// Only the 5 stdin-filter commands (`cat`, `head`, `tail`, `wc`, `grep`) relax omitted
/// operand checks under `StdinSource::Pipe`. All other commands and all flag/`-` rejections
/// are unchanged regardless of `stdin_source`.
pub(crate) fn validate_command_argv_schema_with_stdin(
    exec_name: &str,
    args: &[String],
    stdin_source: StdinSource,
) -> Result<(), (String, &'static str)> {
    match exec_name {
        "ls" => validate_ls(args),
        "pwd" => validate_pwd(args),
        "cat" => validate_cat(args, stdin_source),
        "head" => validate_head_or_tail(args, false, stdin_source),
        "tail" => validate_head_or_tail(args, true, stdin_source),
        "wc" => validate_wc(args, stdin_source),
        "file" => validate_file(args),
        "stat" => validate_stat(args),
        "which" => validate_which(args),
        "rg" => validate_rg(args),
        "grep" => validate_grep(args, stdin_source),
        "find" => validate_find(args),
        "git" => validate_git(args),
        _ => Err((
            format!(
                "Command '{}' has no registered AgentSafe argv schema",
                exec_name
            ),
            "non_allowlisted_command",
        )),
    }
}

fn reject_unsupported_flag(cmd: &str, flag: &str) -> (String, &'static str) {
    (
        format!(
            "Option '{}' on '{}' is outside AgentSafe argv schema and requires approval",
            flag, cmd
        ),
        "unsupported_flag",
    )
}

fn reject_missing_operand(cmd: &str, detail: &str) -> (String, &'static str) {
    (
        format!(
            "Command '{}' requires explicit operand ({}) under AgentSafe schema",
            cmd, detail
        ),
        "missing_operand",
    )
}

fn validate_short_flag_cluster(
    cmd: &str,
    arg: &str,
    allowed_chars: &[char],
    symlink_chars: &[char],
    symlink_pat: &'static str,
) -> Result<(), (String, &'static str)> {
    let chars = &arg[1..];
    if chars.is_empty() {
        return Err(reject_unsupported_flag(cmd, arg));
    }
    for ch in chars.chars() {
        if symlink_chars.contains(&ch) {
            return Err((
                format!(
                    "Symlink-following flag '-{}' on '{}' requires approval (D-P0-08)",
                    ch, cmd
                ),
                symlink_pat,
            ));
        }
        if !allowed_chars.contains(&ch) {
            return Err(reject_unsupported_flag(cmd, arg));
        }
    }
    Ok(())
}

fn is_uint(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn is_tail_count(s: &str) -> bool {
    if let Some(rest) = s.strip_prefix('+') {
        is_uint(rest)
    } else {
        is_uint(s)
    }
}

fn is_safe_glob_value(s: &str) -> bool {
    !s.is_empty() && !s.contains('/') && !s.split('/').any(|p| p == "..")
}

fn is_safe_git_value(s: &str) -> bool {
    !s.is_empty()
        && !s.bytes().any(|b| b < 0x20 || b == 0x7f)
        && !s.contains("..")
        && !s.starts_with('/')
}

fn validate_ls(args: &[String]) -> Result<(), (String, &'static str)> {
    const SHORT: &[char] = &[
        'a', 'A', '1', 'l', 'h', 'F', 'd', 'R', 'r', 't', 'S', 'i', 'n', 'p',
    ];
    let mut after_ddash = false;
    for arg in args {
        if !after_ddash && arg == "--" {
            after_ddash = true;
            continue;
        }
        if !after_ddash && arg.starts_with('-') {
            if arg == "-" {
                return Err(reject_unsupported_flag("ls", arg));
            }
            if arg == "--dereference" || arg == "--dereference-command-line" {
                return Err((
                    format!(
                        "Symlink-following flag '{}' on 'ls' requires approval (D-P0-08)",
                        arg
                    ),
                    "ls_symlink_traversal",
                ));
            }
            if arg.starts_with("--") {
                let ok = matches!(
                    arg.as_str(),
                    "--all"
                        | "--almost-all"
                        | "--directory"
                        | "--human-readable"
                        | "--recursive"
                        | "--reverse"
                        | "--classify"
                        | "--numeric-uid-gid"
                        | "--inode"
                        | "--full-time"
                        | "--group-directories-first"
                        | "--color=never"
                        | "--color=always"
                        | "--color=auto"
                        | "--sort=none"
                        | "--sort=size"
                        | "--sort=time"
                        | "--sort=version"
                        | "--sort=extension"
                        | "--time-style=iso"
                        | "--time-style=long-iso"
                        | "--time-style=full-iso"
                );
                if !ok {
                    return Err(reject_unsupported_flag("ls", arg));
                }
            } else {
                validate_short_flag_cluster("ls", arg, SHORT, &['L', 'H'], "ls_symlink_traversal")?;
            }
        }
    }
    Ok(())
}

fn validate_pwd(args: &[String]) -> Result<(), (String, &'static str)> {
    if args.is_empty() {
        return Ok(());
    }
    if args.len() == 1 && matches!(args[0].as_str(), "-L" | "-P" | "--logical" | "--physical") {
        return Ok(());
    }
    Err((
        "Unsupported argument for read-only 'pwd'".to_string(),
        "unsupported_flag",
    ))
}

fn validate_cat(args: &[String], stdin_source: StdinSource) -> Result<(), (String, &'static str)> {
    const SHORT: &[char] = &['n', 'b', 's', 'E', 'T', 'v', 'A', 'e', 't'];
    let mut after_ddash = false;
    let mut path_count = 0usize;
    for arg in args {
        if !after_ddash && arg == "--" {
            after_ddash = true;
            continue;
        }
        if !after_ddash && arg.starts_with('-') {
            if arg == "-" {
                return Err(reject_unsupported_flag("cat", arg));
            }
            if arg.starts_with("--") {
                if !matches!(
                    arg.as_str(),
                    "--number"
                        | "--number-nonblank"
                        | "--squeeze-blank"
                        | "--show-ends"
                        | "--show-tabs"
                        | "--show-nonprinting"
                        | "--show-all"
                ) {
                    return Err(reject_unsupported_flag("cat", arg));
                }
            } else {
                validate_short_flag_cluster("cat", arg, SHORT, &[], "unsupported_flag")?;
            }
        } else {
            if arg == "-" {
                return Err(reject_unsupported_flag("cat", arg));
            }
            path_count += 1;
        }
    }
    if path_count == 0 && stdin_source != StdinSource::Pipe {
        return Err(reject_missing_operand("cat", "at least one file path"));
    }
    Ok(())
}

fn validate_head_or_tail(
    args: &[String],
    is_tail: bool,
    stdin_source: StdinSource,
) -> Result<(), (String, &'static str)> {
    let cmd = if is_tail { "tail" } else { "head" };
    let mut after_ddash = false;
    let mut path_count = 0usize;
    let mut i = 0usize;

    let valid_count = |v: &str| {
        if is_tail {
            is_tail_count(v)
        } else {
            is_uint(v)
        }
    };

    while i < args.len() {
        let arg = &args[i];
        if !after_ddash && arg == "--" {
            after_ddash = true;
            i += 1;
            continue;
        }
        if !after_ddash && arg.starts_with('-') {
            if arg == "-" {
                return Err(reject_unsupported_flag(cmd, arg));
            }
            if is_tail
                && (arg == "--follow"
                    || arg.starts_with("--follow=")
                    || arg == "--retry"
                    || arg == "--pid"
                    || arg.starts_with("--pid=")
                    || arg == "--sleep-interval"
                    || arg.starts_with("--sleep-interval=")
                    || (!arg.starts_with("--")
                        && (arg[1..].contains('f')
                            || arg[1..].contains('F')
                            || arg[1..].contains('s'))))
            {
                return Err((
                    format!(
                        "Continuous follow/wait option '{}' on 'tail' requires approval",
                        arg
                    ),
                    "tail_follow_flag",
                ));
            }
            if arg == "-n" || arg == "-c" || arg == "--lines" || arg == "--bytes" {
                let Some(val) = args.get(i + 1) else {
                    return Err(reject_unsupported_flag(cmd, arg));
                };
                if !valid_count(val) {
                    return Err(reject_unsupported_flag(cmd, arg));
                }
                i += 2;
                continue;
            }
            if let Some(rest) = arg
                .strip_prefix("--lines=")
                .or_else(|| arg.strip_prefix("--bytes="))
            {
                if !valid_count(rest) {
                    return Err(reject_unsupported_flag(cmd, arg));
                }
                i += 1;
                continue;
            }
            if !arg.starts_with("--")
                && (arg.starts_with("-n") || arg.starts_with("-c"))
                && arg.len() > 2
            {
                if !valid_count(&arg[2..]) {
                    return Err(reject_unsupported_flag(cmd, arg));
                }
                i += 1;
                continue;
            }
            if arg.starts_with("--") {
                if !matches!(
                    arg.as_str(),
                    "--quiet" | "--silent" | "--verbose" | "--zero-terminated"
                ) {
                    return Err(reject_unsupported_flag(cmd, arg));
                }
            } else {
                validate_short_flag_cluster(cmd, arg, &['q', 'v', 'z'], &[], "unsupported_flag")?;
            }
        } else {
            if arg == "-" {
                return Err(reject_unsupported_flag(cmd, arg));
            }
            path_count += 1;
        }
        i += 1;
    }

    if path_count == 0 && stdin_source != StdinSource::Pipe {
        return Err(reject_missing_operand(cmd, "at least one file path"));
    }
    Ok(())
}

fn validate_wc(args: &[String], stdin_source: StdinSource) -> Result<(), (String, &'static str)> {
    const SHORT: &[char] = &['l', 'w', 'c', 'm', 'L'];
    let mut after_ddash = false;
    let mut path_count = 0usize;
    for arg in args {
        if !after_ddash && arg == "--" {
            after_ddash = true;
            continue;
        }
        if !after_ddash && arg.starts_with('-') {
            if arg == "-" {
                return Err(reject_unsupported_flag("wc", arg));
            }
            if arg.starts_with("--") {
                if !matches!(
                    arg.as_str(),
                    "--lines" | "--words" | "--bytes" | "--chars" | "--max-line-length"
                ) {
                    return Err(reject_unsupported_flag("wc", arg));
                }
            } else {
                validate_short_flag_cluster("wc", arg, SHORT, &[], "unsupported_flag")?;
            }
        } else {
            if arg == "-" {
                return Err(reject_unsupported_flag("wc", arg));
            }
            path_count += 1;
        }
    }
    if path_count == 0 && stdin_source != StdinSource::Pipe {
        return Err(reject_missing_operand("wc", "at least one file path"));
    }
    Ok(())
}

fn validate_file(args: &[String]) -> Result<(), (String, &'static str)> {
    const SHORT: &[char] = &['b', 'h', 'i', 'N'];
    let mut after_ddash = false;
    let mut path_count = 0usize;
    for arg in args {
        if !after_ddash && arg == "--" {
            after_ddash = true;
            continue;
        }
        if !after_ddash && arg.starts_with('-') {
            if arg == "-" {
                return Err(reject_unsupported_flag("file", arg));
            }
            if arg == "--dereference" {
                return Err((
                    "Symlink-following flag '--dereference' on 'file' requires approval (D-P0-08)"
                        .to_string(),
                    "file_symlink_traversal",
                ));
            }
            if arg.starts_with("--") {
                if !matches!(
                    arg.as_str(),
                    "--brief"
                        | "--mime"
                        | "--mime-type"
                        | "--mime-encoding"
                        | "--no-dereference"
                        | "--no-pad"
                ) {
                    return Err(reject_unsupported_flag("file", arg));
                }
            } else {
                validate_short_flag_cluster("file", arg, SHORT, &['L'], "file_symlink_traversal")?;
            }
        } else {
            if arg == "-" {
                return Err(reject_unsupported_flag("file", arg));
            }
            path_count += 1;
        }
    }
    if path_count == 0 {
        return Err(reject_missing_operand("file", "at least one file path"));
    }
    Ok(())
}

fn validate_stat(args: &[String]) -> Result<(), (String, &'static str)> {
    let mut after_ddash = false;
    let mut path_count = 0usize;
    for arg in args {
        if !after_ddash && arg == "--" {
            after_ddash = true;
            continue;
        }
        if !after_ddash && arg.starts_with('-') {
            if arg == "-L" || arg == "--dereference" {
                return Err((
                    format!(
                        "Symlink-following flag '{}' on 'stat' requires approval (D-P0-08)",
                        arg
                    ),
                    "stat_symlink_traversal",
                ));
            }
            if !matches!(arg.as_str(), "-t" | "--terse") {
                return Err(reject_unsupported_flag("stat", arg));
            }
        } else {
            path_count += 1;
        }
    }
    if path_count == 0 {
        return Err(reject_missing_operand("stat", "at least one file path"));
    }
    Ok(())
}

fn validate_which(args: &[String]) -> Result<(), (String, &'static str)> {
    let mut after_ddash = false;
    let mut cmd_count = 0usize;
    for arg in args {
        if !after_ddash && arg == "--" {
            after_ddash = true;
            continue;
        }
        if !after_ddash && arg.starts_with('-') {
            if !matches!(arg.as_str(), "-a" | "--all") {
                return Err(reject_unsupported_flag("which", arg));
            }
        } else {
            if arg.is_empty()
                || arg.contains('/')
                || !arg
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
            {
                return Err((
                    format!("Target '{}' for 'which' must be a bare command name", arg),
                    "unsupported_flag",
                ));
            }
            cmd_count += 1;
        }
    }
    if cmd_count == 0 {
        return Err(reject_missing_operand("which", "at least one command name"));
    }
    Ok(())
}

fn validate_rg(args: &[String]) -> Result<(), (String, &'static str)> {
    const SHORT_BOOL: &[char] = &[
        'n', 'N', 'H', 'I', 'l', 'c', 'i', 's', 'S', 'F', 'w', 'v', 'q', 'u', 'o', 'h', '0', 'a',
        'U',
    ];
    let mut after_ddash = false;
    let mut has_e = false;
    let mut has_files_flag = false;
    let mut pos_count = 0usize;
    let mut i = 0usize;

    while i < args.len() {
        let arg = &args[i];
        if !after_ddash && arg == "--" {
            after_ddash = true;
            i += 1;
            continue;
        }
        if !after_ddash && arg.starts_with('-') {
            if arg == "-" {
                return Err(reject_unsupported_flag("rg", arg));
            }
            if arg == "--pre"
                || arg.starts_with("--pre=")
                || arg == "--pre-glob"
                || arg.starts_with("--pre-glob=")
                || arg == "--hostname-bin"
                || arg.starts_with("--hostname-bin=")
                || arg == "--hyperlink-format"
                || arg.starts_with("--hyperlink-format=")
            {
                return Err((
                    format!(
                        "External-program option '{}' on 'rg' requires approval",
                        arg
                    ),
                    "rg_external_exec_flag",
                ));
            }
            if arg == "--follow"
                || arg == "--search-zip"
                || arg == "-f"
                || arg == "--file"
                || arg.starts_with("--file=")
                || arg == "--ignore-file"
                || arg.starts_with("--ignore-file=")
                || (!arg.starts_with("--")
                    && arg.starts_with('-')
                    && (arg[1..].contains('L') || arg[1..].contains('z')))
            {
                return Err((
                    format!(
                        "Unsafe traversal/filter flag '{}' on 'rg' requires approval",
                        arg
                    ),
                    "rg_unsafe_flag",
                ));
            }

            if matches!(
                arg.as_str(),
                "-A" | "-B"
                    | "-C"
                    | "-m"
                    | "-d"
                    | "--after-context"
                    | "--before-context"
                    | "--context"
                    | "--max-count"
                    | "--max-depth"
            ) {
                let Some(val) = args.get(i + 1) else {
                    return Err(reject_unsupported_flag("rg", arg));
                };
                if !is_uint(val) {
                    return Err(reject_unsupported_flag("rg", arg));
                }
                i += 2;
                continue;
            }
            if let Some(val) = arg
                .strip_prefix("--after-context=")
                .or_else(|| arg.strip_prefix("--before-context="))
                .or_else(|| arg.strip_prefix("--context="))
                .or_else(|| arg.strip_prefix("--max-count="))
                .or_else(|| arg.strip_prefix("--max-depth="))
            {
                if !is_uint(val) {
                    return Err(reject_unsupported_flag("rg", arg));
                }
                i += 1;
                continue;
            }
            if matches!(
                arg.as_str(),
                "-e" | "--regexp"
                    | "-g"
                    | "--glob"
                    | "--iglob"
                    | "-t"
                    | "--type"
                    | "-T"
                    | "--type-not"
                    | "-E"
                    | "--encoding"
            ) {
                let Some(val) = args.get(i + 1) else {
                    return Err(reject_unsupported_flag("rg", arg));
                };
                if val.is_empty() {
                    return Err(reject_unsupported_flag("rg", arg));
                }
                if matches!(arg.as_str(), "-g" | "--glob" | "--iglob") && !is_safe_glob_value(val) {
                    return Err(reject_unsupported_flag("rg", arg));
                }
                if arg == "-e" || arg == "--regexp" {
                    has_e = true;
                }
                i += 2;
                continue;
            }
            if let Some(val) = arg
                .strip_prefix("--glob=")
                .or_else(|| arg.strip_prefix("--iglob="))
            {
                if !is_safe_glob_value(val) {
                    return Err(reject_unsupported_flag("rg", arg));
                }
                i += 1;
                continue;
            }
            if let Some(val) = arg
                .strip_prefix("--type=")
                .or_else(|| arg.strip_prefix("--type-not="))
                .or_else(|| arg.strip_prefix("--encoding="))
                .or_else(|| arg.strip_prefix("--regexp="))
            {
                if val.is_empty() {
                    return Err(reject_unsupported_flag("rg", arg));
                }
                if arg.starts_with("--regexp=") {
                    has_e = true;
                }
                i += 1;
                continue;
            }

            if arg.starts_with("--") {
                if arg == "--files" {
                    has_files_flag = true;
                    i += 1;
                    continue;
                }
                if !matches!(
                    arg.as_str(),
                    "--line-number"
                        | "--no-line-number"
                        | "--with-filename"
                        | "--no-filename"
                        | "--no-heading"
                        | "--heading"
                        | "--files-with-matches"
                        | "--count"
                        | "--count-matches"
                        | "--ignore-case"
                        | "--case-sensitive"
                        | "--smart-case"
                        | "--fixed-strings"
                        | "--word-regexp"
                        | "--invert-match"
                        | "--quiet"
                        | "--hidden"
                        | "--no-ignore"
                        | "--only-matching"
                        | "--json"
                        | "--vimgrep"
                        | "--null"
                        | "--unrestricted"
                        | "--multiline"
                        | "--color=never"
                        | "--color=always"
                        | "--color=auto"
                        | "--sort=path"
                        | "--sort=none"
                ) {
                    return Err(reject_unsupported_flag("rg", arg));
                }
            } else {
                validate_short_flag_cluster("rg", arg, SHORT_BOOL, &[], "unsupported_flag")?;
            }
        } else {
            pos_count += 1;
        }
        i += 1;
    }

    if !has_files_flag && !has_e && pos_count == 0 {
        return Err(reject_missing_operand("rg", "search pattern"));
    }
    Ok(())
}

fn validate_grep(args: &[String], stdin_source: StdinSource) -> Result<(), (String, &'static str)> {
    const SHORT_BOOL: &[char] = &[
        'r', 'n', 'H', 'h', 'i', 'v', 'w', 'x', 'F', 'E', 'G', 'l', 'c', 'o', 'q', 's', 'b', 'I',
    ];
    let mut after_ddash = false;
    let mut has_e = false;
    let mut is_recursive = false;
    let mut pos_count = 0usize;
    let mut i = 0usize;

    while i < args.len() {
        let arg = &args[i];
        if !after_ddash && arg == "--" {
            after_ddash = true;
            i += 1;
            continue;
        }
        if !after_ddash && arg.starts_with('-') {
            if arg == "-" {
                return Err(reject_unsupported_flag("grep", arg));
            }
            if arg == "--dereference-recursive"
                || (!arg.starts_with("--") && arg.starts_with('-') && arg[1..].contains('R'))
            {
                return Err((
                    "Symlink-following recursive grep '-R' requires approval (D-P0-08)".to_string(),
                    "grep_symlink_traversal",
                ));
            }
            if arg == "-f"
                || arg == "--file"
                || arg.starts_with("--file=")
                || arg == "--exclude-from"
                || arg.starts_with("--exclude-from=")
            {
                return Err((
                    format!("File-input option '{}' on 'grep' requires approval", arg),
                    "grep_unsafe_flag",
                ));
            }
            if matches!(arg.as_str(), "-A" | "-B" | "-C" | "-m") {
                let Some(val) = args.get(i + 1) else {
                    return Err(reject_unsupported_flag("grep", arg));
                };
                if !is_uint(val) {
                    return Err(reject_unsupported_flag("grep", arg));
                }
                i += 2;
                continue;
            }
            if arg == "-e" || arg == "--regexp" {
                if args.get(i + 1).is_none() {
                    return Err(reject_unsupported_flag("grep", arg));
                }
                has_e = true;
                i += 2;
                continue;
            }
            if let Some(val) = arg
                .strip_prefix("--after-context=")
                .or_else(|| arg.strip_prefix("--before-context="))
                .or_else(|| arg.strip_prefix("--context="))
                .or_else(|| arg.strip_prefix("--max-count="))
            {
                if !is_uint(val) {
                    return Err(reject_unsupported_flag("grep", arg));
                }
                i += 1;
                continue;
            }
            if let Some(val) = arg
                .strip_prefix("--include=")
                .or_else(|| arg.strip_prefix("--exclude="))
                .or_else(|| arg.strip_prefix("--exclude-dir="))
            {
                if !is_safe_glob_value(val) {
                    return Err(reject_unsupported_flag("grep", arg));
                }
                i += 1;
                continue;
            }
            if arg.starts_with("--") {
                if arg == "--recursive" {
                    is_recursive = true;
                    i += 1;
                    continue;
                }
                if !matches!(
                    arg.as_str(),
                    "--line-number"
                        | "--with-filename"
                        | "--no-filename"
                        | "--ignore-case"
                        | "--invert-match"
                        | "--word-regexp"
                        | "--line-regexp"
                        | "--fixed-strings"
                        | "--extended-regexp"
                        | "--basic-regexp"
                        | "--files-with-matches"
                        | "--files-without-match"
                        | "--count"
                        | "--only-matching"
                        | "--quiet"
                        | "--silent"
                        | "--no-messages"
                        | "--binary-files=without-match"
                        | "--color=never"
                        | "--color=always"
                        | "--color=auto"
                ) {
                    return Err(reject_unsupported_flag("grep", arg));
                }
            } else {
                validate_short_flag_cluster("grep", arg, SHORT_BOOL, &[], "unsupported_flag")?;
                if arg[1..].contains('r') {
                    is_recursive = true;
                }
            }
        } else {
            pos_count += 1;
        }
        i += 1;
    }

    let ok = if is_recursive {
        pos_count >= 1
    } else if has_e {
        stdin_source == StdinSource::Pipe || pos_count >= 1
    } else if stdin_source == StdinSource::Pipe {
        pos_count >= 1
    } else {
        pos_count >= 2
    };
    if !ok {
        return Err(reject_missing_operand(
            "grep",
            "pattern and file target (or -r)",
        ));
    }
    Ok(())
}

fn validate_find(args: &[String]) -> Result<(), (String, &'static str)> {
    let mut i = 0usize;
    if args.first().map(String::as_str) == Some("-P") {
        i = 1;
    }

    let mut path_count = 0usize;
    while i < args.len() && !args[i].starts_with('-') {
        path_count += 1;
        i += 1;
    }
    if path_count == 0 {
        return Err(reject_missing_operand("find", "at least one starting path"));
    }

    while i < args.len() {
        let arg = &args[i];
        if matches!(arg.as_str(), "-L" | "-H" | "-follow") {
            return Err((
                format!(
                    "Symlink-following find flag '{}' requires approval (D-P0-08)",
                    arg
                ),
                "find_symlink_traversal",
            ));
        }
        match arg.as_str() {
            "-depth" | "-daystart" | "-empty" | "-false" | "-true" | "-nouser" | "-nogroup"
            | "-readable" | "-not" | "-a" | "-and" | "-o" | "-or" | "-print" | "-print0" => {
                i += 1;
            }
            "-mindepth" | "-maxdepth" | "-inum" => {
                let Some(val) = args.get(i + 1) else {
                    return Err(reject_unsupported_flag("find", arg));
                };
                if !is_uint(val) {
                    return Err(reject_unsupported_flag("find", arg));
                }
                i += 2;
            }
            "-type" => {
                let Some(val) = args.get(i + 1) else {
                    return Err(reject_unsupported_flag("find", arg));
                };
                if val.is_empty()
                    || !val
                        .chars()
                        .all(|c| matches!(c, 'b' | 'c' | 'd' | 'p' | 'f' | 'l' | 's' | 'D'))
                {
                    return Err(reject_unsupported_flag("find", arg));
                }
                i += 2;
            }
            "-name" | "-iname" | "-path" | "-ipath" | "-wholename" | "-iwholename" | "-size"
            | "-mtime" | "-mmin" | "-ctime" | "-atime" | "-perm" | "-links" | "-user"
            | "-group" => {
                let Some(val) = args.get(i + 1) else {
                    return Err(reject_unsupported_flag("find", arg));
                };
                if val.is_empty() {
                    return Err(reject_unsupported_flag("find", arg));
                }
                i += 2;
            }
            _ => return Err(reject_unsupported_flag("find", arg)),
        }
    }

    Ok(())
}

fn validate_git(args: &[String]) -> Result<(), (String, &'static str)> {
    let Some(subcmd) = args.first() else {
        return Err(("Missing git subcommand".to_string(), "git_missing_subcmd"));
    };
    if subcmd.starts_with('-') {
        return Err((
            format!(
                "Pre-subcommand git option '{}' may alter external helpers/config and requires approval",
                subcmd
            ),
            "git_global_option",
        ));
    }
    if !matches!(
        subcmd.as_str(),
        "status" | "log" | "diff" | "show" | "branch" | "rev-parse"
    ) {
        return Err((
            format!("Git subcommand '{}' is not in read-only allowlist", subcmd),
            "git_non_readonly_subcmd",
        ));
    }

    let sub_args = &args[1..];
    for arg in sub_args {
        if arg == "--" {
            break;
        }
        if arg == "--ext-diff"
            || arg == "--textconv"
            || arg == "--output"
            || arg.starts_with("--output=")
            || arg == "-o"
            || arg == "--exec"
            || arg.starts_with("--exec=")
            || arg == "--upload-pack"
            || arg.starts_with("--upload-pack=")
            || arg == "--receive-pack"
            || arg.starts_with("--receive-pack=")
            || arg == "--show-signature"
        {
            return Err((
                format!(
                    "Git option '{}' may invoke external tools or write output and requires approval",
                    arg
                ),
                "git_external_exec_flag",
            ));
        }
    }

    match subcmd.as_str() {
        "status" => validate_git_status(sub_args),
        "log" => validate_git_log(sub_args),
        "diff" => validate_git_diff(sub_args),
        "show" => validate_git_show(sub_args),
        "branch" => validate_git_branch(sub_args),
        "rev-parse" => validate_git_rev_parse(sub_args),
        _ => unreachable!(),
    }
}

fn validate_git_status(args: &[String]) -> Result<(), (String, &'static str)> {
    let mut after_ddash = false;
    for arg in args {
        if !after_ddash && arg == "--" {
            after_ddash = true;
            continue;
        }
        if !after_ddash
            && arg.starts_with('-')
            && !matches!(
                arg.as_str(),
                "-s" | "--short"
                    | "-b"
                    | "--branch"
                    | "--porcelain"
                    | "--porcelain=v1"
                    | "--porcelain=v2"
                    | "-u"
                    | "--untracked-files"
                    | "--untracked-files=no"
                    | "--untracked-files=normal"
                    | "--untracked-files=all"
                    | "-uno"
                    | "-unormal"
                    | "-uall"
                    | "--ignored"
                    | "--no-renames"
                    | "--show-stash"
                    | "--ahead-behind"
                    | "--no-ahead-behind"
                    | "-v"
                    | "--verbose"
                    | "-z"
            )
        {
            return Err(reject_unsupported_flag("git status", arg));
        }
    }
    Ok(())
}

fn validate_git_log(args: &[String]) -> Result<(), (String, &'static str)> {
    let mut after_ddash = false;
    let mut i = 0usize;
    while i < args.len() {
        let arg = &args[i];
        if !after_ddash && arg == "--" {
            after_ddash = true;
            i += 1;
            continue;
        }
        if !after_ddash && arg.starts_with('-') {
            if let Some(count) = arg.strip_prefix('-') {
                if is_uint(count) {
                    i += 1;
                    continue;
                }
            }
            if let Some(count) = arg.strip_prefix("-n") {
                if is_uint(count) {
                    i += 1;
                    continue;
                }
            }
            if arg == "-n" || arg == "--max-count" || arg == "--skip" {
                let Some(val) = args.get(i + 1) else {
                    return Err(reject_unsupported_flag("git log", arg));
                };
                if !is_uint(val) {
                    return Err(reject_unsupported_flag("git log", arg));
                }
                i += 2;
                continue;
            }
            if let Some(val) = arg
                .strip_prefix("--max-count=")
                .or_else(|| arg.strip_prefix("--skip="))
            {
                if !is_uint(val) {
                    return Err(reject_unsupported_flag("git log", arg));
                }
                i += 1;
                continue;
            }
            if arg == "-S" || arg == "-G" {
                let Some(val) = args.get(i + 1) else {
                    return Err(reject_unsupported_flag("git log", arg));
                };
                if val.is_empty() {
                    return Err(reject_unsupported_flag("git log", arg));
                }
                i += 2;
                continue;
            }
            if let Some(val) = arg
                .strip_prefix("--format=")
                .or_else(|| arg.strip_prefix("--pretty="))
                .or_else(|| arg.strip_prefix("--date="))
                .or_else(|| arg.strip_prefix("--since="))
                .or_else(|| arg.strip_prefix("--after="))
                .or_else(|| arg.strip_prefix("--until="))
                .or_else(|| arg.strip_prefix("--before="))
                .or_else(|| arg.strip_prefix("--author="))
                .or_else(|| arg.strip_prefix("--grep="))
            {
                if !is_safe_git_value(val) {
                    return Err(reject_unsupported_flag("git log", arg));
                }
                i += 1;
                continue;
            }
            if !matches!(
                arg.as_str(),
                "--oneline"
                    | "--stat"
                    | "--numstat"
                    | "--shortstat"
                    | "--name-only"
                    | "--name-status"
                    | "--graph"
                    | "--decorate"
                    | "--no-decorate"
                    | "--abbrev-commit"
                    | "--no-abbrev-commit"
                    | "--all"
                    | "--branches"
                    | "--tags"
                    | "--remotes"
                    | "--first-parent"
                    | "--merges"
                    | "--no-merges"
                    | "-p"
                    | "--patch"
                    | "--no-ext-diff"
                    | "--no-textconv"
                    | "--color=never"
                    | "--color=always"
                    | "--color=auto"
            ) {
                return Err(reject_unsupported_flag("git log", arg));
            }
        }
        i += 1;
    }
    Ok(())
}

fn validate_git_diff(args: &[String]) -> Result<(), (String, &'static str)> {
    let mut after_ddash = false;
    for arg in args {
        if !after_ddash && arg == "--" {
            after_ddash = true;
            continue;
        }
        if !after_ddash && arg.starts_with('-') {
            if let Some(val) = arg
                .strip_prefix("-U")
                .or_else(|| arg.strip_prefix("--unified="))
            {
                if !is_uint(val) {
                    return Err(reject_unsupported_flag("git diff", arg));
                }
                continue;
            }
            if let Some(val) = arg.strip_prefix("--diff-filter=") {
                if val.is_empty()
                    || !val
                        .chars()
                        .all(|c| matches!(c, 'A' | 'C' | 'D' | 'M' | 'R' | 'T' | 'U' | 'X' | 'B'))
                {
                    return Err(reject_unsupported_flag("git diff", arg));
                }
                continue;
            }
            if !matches!(
                arg.as_str(),
                "--staged"
                    | "--cached"
                    | "--stat"
                    | "--numstat"
                    | "--shortstat"
                    | "--name-only"
                    | "--name-status"
                    | "--summary"
                    | "--check"
                    | "--no-ext-diff"
                    | "--no-textconv"
                    | "--word-diff"
                    | "--ignore-space-change"
                    | "-b"
                    | "--ignore-all-space"
                    | "-w"
                    | "--ignore-blank-lines"
                    | "-M"
                    | "-C"
                    | "--color=never"
                    | "--color=always"
                    | "--color=auto"
            ) {
                return Err(reject_unsupported_flag("git diff", arg));
            }
        }
    }
    Ok(())
}

fn validate_git_show(args: &[String]) -> Result<(), (String, &'static str)> {
    let mut after_ddash = false;
    for arg in args {
        if !after_ddash && arg == "--" {
            after_ddash = true;
            continue;
        }
        if !after_ddash && arg.starts_with('-') {
            if let Some(val) = arg
                .strip_prefix("--format=")
                .or_else(|| arg.strip_prefix("--pretty="))
            {
                if !is_safe_git_value(val) {
                    return Err(reject_unsupported_flag("git show", arg));
                }
                continue;
            }
            if !matches!(
                arg.as_str(),
                "--stat"
                    | "--numstat"
                    | "--shortstat"
                    | "--name-only"
                    | "--name-status"
                    | "--oneline"
                    | "--no-patch"
                    | "-s"
                    | "--no-ext-diff"
                    | "--no-textconv"
                    | "--color=never"
                    | "--color=always"
                    | "--color=auto"
            ) {
                return Err(reject_unsupported_flag("git show", arg));
            }
        }
    }
    Ok(())
}

fn validate_git_branch(args: &[String]) -> Result<(), (String, &'static str)> {
    for arg in args {
        if !matches!(
            arg.as_str(),
            "-a" | "--all"
                | "-r"
                | "--remotes"
                | "-v"
                | "-vv"
                | "--verbose"
                | "-l"
                | "--list"
                | "--show-current"
                | "--merged"
                | "--no-merged"
                | "--color=never"
                | "--color=always"
                | "--color=auto"
        ) {
            return Err((
                format!("Git branch argument '{}' requires approval", arg),
                "git_branch_mutating_or_unknown",
            ));
        }
    }
    Ok(())
}

fn validate_git_rev_parse(args: &[String]) -> Result<(), (String, &'static str)> {
    let mut after_ddash = false;
    let mut pos_count = 0usize;
    let mut has_query_flag = false;
    for arg in args {
        if !after_ddash && arg == "--" {
            after_ddash = true;
            continue;
        }
        if !after_ddash && arg.starts_with('-') {
            if matches!(
                arg.as_str(),
                "--show-toplevel" | "--git-dir" | "--is-inside-work-tree" | "--is-bare-repository"
            ) {
                has_query_flag = true;
            } else if !matches!(
                arg.as_str(),
                "--abbrev-ref" | "--short" | "--verify" | "--symbolic-full-name"
            ) {
                return Err(reject_unsupported_flag("git rev-parse", arg));
            }
        } else {
            pos_count += 1;
        }
    }
    if !has_query_flag && pos_count == 0 {
        return Err(reject_missing_operand("git rev-parse", "ref or query flag"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_review::normalization::TestTrustedBinEnv;
    use crate::command_policy::{AgentPolicyAction, CommandPolicy, AGENT_SAFE_INITIAL_ALLOWLIST};

    #[test]
    fn test_step6_3_allowlist_schema_catalog_covers_all_initial_commands() {
        assert_eq!(
            ALLOWLIST_ARGV_SCHEMAS.len(),
            AGENT_SAFE_INITIAL_ALLOWLIST.len()
        );
        for cmd in AGENT_SAFE_INITIAL_ALLOWLIST {
            assert!(
                ALLOWLIST_ARGV_SCHEMAS.iter().any(|doc| doc.command == *cmd),
                "Missing ALLOWLIST_ARGV_SCHEMAS entry for '{}'",
                cmd
            );
        }
    }

    #[test]
    fn test_step6_3_per_command_argv_schemas_accept_valid_and_reject_dangerous_or_unknown() {
        let bin_env = TestTrustedBinEnv::new(AGENT_SAFE_INITIAL_ALLOWLIST);
        let ctx = bin_env.normalization_context();
        let safe_cases = [
            "ls -la",
            "ls --color=never --sort=time -lh",
            "pwd",
            "pwd -P",
            "cat -n Cargo.toml",
            "head -n 50 src/main.rs",
            "head --lines=20 Cargo.toml",
            "tail -n +5 Cargo.toml",
            "tail --lines=10 Cargo.toml",
            "wc -lw Cargo.toml",
            "file --brief Cargo.toml",
            "stat -t Cargo.toml",
            "which -a ls",
            "rg --max-count=5 --smart-case \"fn \" src/",
            "rg -e TODO -g \"*.rs\" src/",
            "grep -rn TODO .",
            "grep '--include=*.rs' -rn TODO .",
            "find . -type f -maxdepth 2 -name \"*.rs\"",
            "git status -s",
            "git log --format=oneline -n 5",
            "git diff --stat --no-ext-diff HEAD",
            "git show --oneline --no-patch HEAD",
            "git branch -a",
            "git rev-parse --abbrev-ref HEAD",
        ];
        for cmd in safe_cases {
            let eval = CommandPolicy::evaluate_for_agent_with_context(cmd, &ctx);
            assert_eq!(
                eval.action,
                AgentPolicyAction::AgentSafe,
                "Expected '{}' to match Step 6.3 argv schema as AgentSafe, got {:?}",
                cmd,
                eval
            );
        }

        let review_cases = [
            // Unknown flags / outside schema
            "ls --unknown-flag",
            "ls --hyperlink=auto",
            "ls -L .",
            "ls --dereference .",
            "pwd /tmp",
            "pwd -x",
            "cat",
            "cat -",
            "cat --unknown Cargo.toml",
            "head",
            "head -n abc Cargo.toml",
            "tail",
            "tail -f Cargo.toml",
            "tail -F Cargo.toml",
            "tail --follow Cargo.toml",
            "tail --sleep-interval=1 Cargo.toml",
            "wc",
            "wc --files0-from=list.txt",
            "file",
            "file -L Cargo.toml",
            "file --magic-file=m Cargo.toml",
            "stat",
            "stat -L Cargo.toml",
            "stat --printf=x Cargo.toml",
            "which",
            "which --read-alias ls",
            "which /usr/bin/ls",
            "rg",
            "rg --pre ./script.sh pattern",
            "rg --pre=./script.sh pattern",
            "rg -L pattern src/",
            "rg -z pattern src/",
            "rg -f patterns.txt src/",
            "rg --unknown pattern src/",
            "grep pattern",
            "grep -R TODO .",
            "grep --dereference-recursive TODO .",
            "grep -f pat.txt Cargo.toml",
            "grep --unknown TODO Cargo.toml",
            "find",
            "find . -L",
            "find . -H",
            "find . -follow",
            "find . -unknown-pred",
            "git",
            "git -C /tmp status",
            "git -c core.pager=sh status",
            "git --no-pager status",
            "git status --unknown",
            "git log --show-signature",
            "git log --ext-diff",
            "git diff --no-index a b",
            "git diff --ext-diff",
            "git show --output=out.txt HEAD",
            "git branch new-branch",
            "git branch -D old",
            "git rev-parse --resolve-git-dir .git",
            "git rev-parse --sq-quote foo",
            "ls FOO=bar",
            "ls --color=",
        ];
        for cmd in review_cases {
            let eval = CommandPolicy::evaluate_for_agent_with_context(cmd, &ctx);
            assert_eq!(
                eval.action,
                AgentPolicyAction::AgentReview,
                "Expected '{}' outside schema or with dangerous flag to be AgentReview, got {:?}",
                cmd,
                eval
            );
        }

        let block_cases = [
            "find . -delete",
            "find . -exec rm {} +",
            "find . -fprintf out.txt x",
            "git reset --hard",
            "git clean -fdx",
        ];
        for cmd in block_cases {
            let eval = CommandPolicy::evaluate_for_agent_with_context(cmd, &ctx);
            assert_eq!(
                eval.action,
                AgentPolicyAction::AgentBlock,
                "Expected '{}' to be AgentBlock, got {:?}",
                cmd,
                eval
            );
        }
    }
}
