use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

/// Shell Integration 設定モード（D-A1 により既定値は `auto`）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ShellIntegrationMode {
    #[default]
    Auto,
    Off,
}

/// 判定対象シェル種別
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShellKind {
    Bash,
    Zsh,
    Fish,
    Unsupported,
}

/// PTY セッションまたは設定上の Shell Integration 状態
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShellIntegrationState {
    Active,
    Disabled,
    Unsupported,
    Fallback,
}

/// フロントエンド／IPC へ公開する Shell Integration 状態サマリ
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellIntegrationStatus {
    pub mode: ShellIntegrationMode,
    pub shell_kind: ShellKind,
    pub state: ShellIntegrationState,
    pub script_dir: Option<String>,
    pub reason: Option<String>,
}

/// PTY 起動時に適用する統合引数・環境変数・補助 nonce をまとめた起動計画
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellLaunchPlan {
    pub args: Vec<String>,
    pub env_set: Vec<(String, String)>,
    pub env_remove: Vec<String>,
    pub nonce: Option<String>,
    pub status: ShellIntegrationStatus,
}

/// シェル別の組み込み統合スクリプト定義（Step 1.3〜1.5 で順次登録）
#[derive(Debug, Clone, Copy, Default)]
pub struct ShellScripts {
    pub bash: Option<&'static str>,
    pub zsh_zshenv: Option<&'static str>,
    pub zsh_zprofile: Option<&'static str>,
    pub zsh_zshrc: Option<&'static str>,
    pub fish: Option<&'static str>,
}

/// Bash 対話シェル用 Shell Integration スクリプト（Step 1.3 / §4.5 準拠）
/// - `bash --init-file waddle.bash` 経由で読み込まれ、ユーザー `~/.bashrc` 等を一切書き換えない（D-C2）。
/// - 副作用のある DEBUG trap による OSC 633;E は出力せず、OSC 133 (A/B/C/D) と OSC 7 を出力する。
pub const BASH_INTEGRATION_SCRIPT: &str = r#"# Waddle Shell Integration for Bash
[[ $- == *i* ]] || return 0 2>/dev/null || exit 0

if [[ "${WADDLE_SHELL_INTEGRATION_PID:-}" == "$$" ]]; then
    return 0 2>/dev/null || exit 0
fi
WADDLE_SHELL_INTEGRATION_PID="$$"

__waddle_osc_nonce="${WADDLE_OSC_NONCE:-}"
__waddle_login_shell="${WADDLE_LOGIN_SHELL:-}"
unset WADDLE_OSC_NONCE WADDLE_LOGIN_SHELL

if [[ "${__waddle_login_shell}" == "1" ]]; then
    if [[ -r /etc/profile ]]; then
        source /etc/profile
    fi
    if [[ -r ~/.bash_profile ]]; then
        source ~/.bash_profile
    elif [[ -r ~/.bash_login ]]; then
        source ~/.bash_login
    elif [[ -r ~/.profile ]]; then
        source ~/.profile
    fi
else
    if [[ -r ~/.bashrc ]]; then
        source ~/.bashrc
    fi
fi

if [[ "${__waddle_initialized:-}" == "$$" ]]; then
    return 0 2>/dev/null || exit 0
fi
__waddle_initialized="$$"
__waddle_cmd_started=""

if (( BASH_VERSINFO[0] < 4 || (BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] < 4) )); then
    return 0 2>/dev/null || exit 0
fi

__waddle_urlencode_path() {
    local LC_ALL=C LC_CTYPE=C
    local raw="$1"
    local len="${#raw}"
    local i ch hex
    __waddle_encoded_pwd=""
    for (( i = 0; i < len; i++ )); do
        ch="${raw:i:1}"
        case "$ch" in
            [a-zA-Z0-9.~_/-])
                __waddle_encoded_pwd+="$ch"
                ;;
            *)
                printf -v hex '%%%02X' "'$ch"
                __waddle_encoded_pwd+="$hex"
                ;;
        esac
    done
}

__waddle_emit_osc7() {
    local current_pwd="${PWD:-}"
    if [[ -n "$current_pwd" ]]; then
        __waddle_urlencode_path "$current_pwd"
        printf '\033]7;file://%s%s\007' "${HOSTNAME:-localhost}" "${__waddle_encoded_pwd}"
    fi
}

__waddle_precmd_start() {
    local __waddle_status=$?
    if [[ -n "${__waddle_cmd_started:-}" ]]; then
        printf '\033]133;D;%s\007' "$__waddle_status"
        __waddle_cmd_started=""
    fi
    __waddle_emit_osc7
    return "$__waddle_status"
}

__waddle_precmd_end() {
    local __waddle_status=$?
    if [[ "${PS1:-}" != *"133;A"* ]]; then
        PS1="\[\033]133;A\007\]${PS1:-}"
    fi
    if [[ "${PS1:-}" != *"133;B"* ]]; then
        PS1="${PS1:-}\[\033]133;B\007\]"
    fi
    if [[ "${PS0:-}" != *"133;C"* ]]; then
        PS0='\033]133;C\007${__waddle_cmd_started:0:$((__waddle_cmd_started=1,0))}'"${PS0:-}"
    fi
    return "$__waddle_status"
}

if [[ "$(declare -p PROMPT_COMMAND 2>/dev/null)" == "declare -a "* ]]; then
    if [[ " ${PROMPT_COMMAND[*]} " != *" __waddle_precmd_start "* ]]; then
        PROMPT_COMMAND=(__waddle_precmd_start "${PROMPT_COMMAND[@]}" __waddle_precmd_end)
    fi
elif [[ -n "${PROMPT_COMMAND:-}" ]]; then
        if [[ "${PROMPT_COMMAND}" != *"__waddle_precmd_start"* ]]; then
        __waddle_pc="${PROMPT_COMMAND%"${PROMPT_COMMAND##*[![:space:]]}"}"
        __waddle_pc="${__waddle_pc%;}"
        PROMPT_COMMAND="__waddle_precmd_start; ${__waddle_pc}; __waddle_precmd_end"
        unset __waddle_pc
    fi
else
    PROMPT_COMMAND="__waddle_precmd_start; __waddle_precmd_end"
fi
"#;

/// Zsh 対話シェル用 `.zshenv` ラッパースクリプト（Step 1.4 / §4.5 / D-P0-02 準拠）
/// - 非対話起動（`zsh -c` 等）では即座に `ZDOTDIR` を復元し、Waddle 変数を掃除した上でユーザー `.zshenv` を source する。
/// - 対話起動ではユーザー `.zshenv` 実行中のみ `ZDOTDIR` を一時復元し、`.zshenv` 内の `ZDOTDIR` 変更も追跡して `.zprofile`/`.zshrc` ラッパーへ引き継ぐ。
pub const ZSH_ZSHENV_SCRIPT: &str = r#"# Waddle Shell Integration for Zsh (.zshenv wrapper)
if [[ ! -o interactive ]]; then
    if [[ "${ZDOTDIR:-}" == "${WADDLE_WRAP_ZDOTDIR:-}" ]]; then
        if (( ${+WADDLE_ORIG_ZDOTDIR} )); then
            export ZDOTDIR="$WADDLE_ORIG_ZDOTDIR"
        else
            unset ZDOTDIR
        fi
    fi
    __waddle_target_zdotdir="${WADDLE_ORIG_ZDOTDIR:-$HOME}"
    __waddle_wrap_dir="${WADDLE_WRAP_ZDOTDIR:-}"
    unset WADDLE_ORIG_ZDOTDIR WADDLE_WRAP_ZDOTDIR WADDLE_OSC_NONCE
    if [[ -n "$__waddle_target_zdotdir" && "$__waddle_target_zdotdir" != "$__waddle_wrap_dir" && -r "$__waddle_target_zdotdir/.zshenv" ]]; then
        source "$__waddle_target_zdotdir/.zshenv"
    fi
    unset __waddle_target_zdotdir __waddle_wrap_dir
else
    if [[ "${ZDOTDIR:-}" == "${WADDLE_WRAP_ZDOTDIR:-}" ]]; then
        if (( ${+WADDLE_ORIG_ZDOTDIR} )); then
            export ZDOTDIR="$WADDLE_ORIG_ZDOTDIR"
        else
            unset ZDOTDIR
        fi
    fi
    __waddle_wrap_dir="${WADDLE_WRAP_ZDOTDIR:-}"
    __waddle_target_zdotdir="${WADDLE_ORIG_ZDOTDIR:-$HOME}"
    __waddle_before_zdotdir="${ZDOTDIR-__WADDLE_UNSET__}"
    if [[ -n "$__waddle_target_zdotdir" && "$__waddle_target_zdotdir" != "$__waddle_wrap_dir" && -r "$__waddle_target_zdotdir/.zshenv" ]]; then
        source "$__waddle_target_zdotdir/.zshenv"
    fi
    if [[ "${ZDOTDIR-__WADDLE_UNSET__}" != "$__waddle_before_zdotdir" ]]; then
        if (( ${+ZDOTDIR} )); then
            export WADDLE_ORIG_ZDOTDIR="$ZDOTDIR"
        else
            unset WADDLE_ORIG_ZDOTDIR
        fi
    fi
    if [[ -n "$__waddle_wrap_dir" ]]; then
        export ZDOTDIR="$__waddle_wrap_dir"
    fi
    unset __waddle_wrap_dir __waddle_target_zdotdir __waddle_before_zdotdir
fi
"#;

/// Zsh ログインシェル用 `.zprofile` ラッパースクリプト（Step 1.4 / §4.5 準拠）
/// - ユーザー `.zprofile` 実行中のみ `ZDOTDIR` を一時復元し、`.zprofile` 内の `ZDOTDIR` 変更も追跡して `.zshrc` ラッパーへ引き継ぐ。
pub const ZSH_ZPROFILE_SCRIPT: &str = r#"# Waddle Shell Integration for Zsh (.zprofile wrapper)
if [[ "${ZDOTDIR:-}" == "${WADDLE_WRAP_ZDOTDIR:-}" ]]; then
    if (( ${+WADDLE_ORIG_ZDOTDIR} )); then
        export ZDOTDIR="$WADDLE_ORIG_ZDOTDIR"
    else
        unset ZDOTDIR
    fi
fi
__waddle_wrap_dir="${WADDLE_WRAP_ZDOTDIR:-}"
__waddle_target_zdotdir="${WADDLE_ORIG_ZDOTDIR:-$HOME}"
__waddle_before_zdotdir="${ZDOTDIR-__WADDLE_UNSET__}"
if [[ -n "$__waddle_target_zdotdir" && "$__waddle_target_zdotdir" != "$__waddle_wrap_dir" && -r "$__waddle_target_zdotdir/.zprofile" ]]; then
    source "$__waddle_target_zdotdir/.zprofile"
fi
if [[ "${ZDOTDIR-__WADDLE_UNSET__}" != "$__waddle_before_zdotdir" ]]; then
    if (( ${+ZDOTDIR} )); then
        export WADDLE_ORIG_ZDOTDIR="$ZDOTDIR"
    else
        unset WADDLE_ORIG_ZDOTDIR
    fi
fi
if [[ -o interactive && -n "$__waddle_wrap_dir" ]]; then
    export ZDOTDIR="$__waddle_wrap_dir"
fi
unset __waddle_wrap_dir __waddle_target_zdotdir __waddle_before_zdotdir
"#;

/// Zsh 対話シェル用 `.zshrc` ラッパースクリプト（Step 1.4 / §4.5 / D-P0-02 / D-P0-03 準拠）
/// - ユーザー `.zshrc` 読込直前に `ZDOTDIR` を本来の値へ即時復元し、`WADDLE_OSC_NONCE` 等を `unset` する。
///   これにより本来の `.zlogin`/`.zlogout` が自然に実行され、ネストした子 `zsh` へ再注入されない。
/// - `OSC 133 (A/B/C/D)`、`OSC 633;E`（高速ネイティブエンコーダ＋`nonce`）、`OSC 7` を出力する。
pub const ZSH_ZSHRC_SCRIPT: &str = r#"# Waddle Shell Integration for Zsh (.zshrc wrapper)
__waddle_wrap_dir="${WADDLE_WRAP_ZDOTDIR:-}"
__waddle_has_orig="${WADDLE_ORIG_ZDOTDIR+1}"
__waddle_orig_dir="${WADDLE_ORIG_ZDOTDIR:-}"
__waddle_osc_nonce="${WADDLE_OSC_NONCE:-}"

if [[ "${ZDOTDIR:-}" == "$__waddle_wrap_dir" ]]; then
    if [[ -n "$__waddle_has_orig" ]]; then
        export ZDOTDIR="$__waddle_orig_dir"
    else
        unset ZDOTDIR
    fi
fi
unset WADDLE_ORIG_ZDOTDIR WADDLE_WRAP_ZDOTDIR WADDLE_OSC_NONCE

__waddle_target_zdotdir="${__waddle_orig_dir:-$HOME}"
if [[ -n "$__waddle_target_zdotdir" && "$__waddle_target_zdotdir" != "$__waddle_wrap_dir" && -r "$__waddle_target_zdotdir/.zshrc" ]]; then
    source "$__waddle_target_zdotdir/.zshrc"
fi
unset __waddle_wrap_dir __waddle_has_orig __waddle_orig_dir __waddle_target_zdotdir

if [[ -o interactive && "${WADDLE_SHELL_INTEGRATION_PID:-}" != "$$" ]]; then
    WADDLE_SHELL_INTEGRATION_PID="$$"
    __waddle_cmd_started=""

    __waddle_escape_633() {
        emulate -L zsh
        local s="${1:0:16384}"
        s="${s//\\/\\\\}"
        s="${s//;/\\x3b}"
        s="${s//$'\n'/\\x0a}"
        s="${s//$'\r'/\\x0d}"
        s="${s//$'\t'/\\x09}"
        if [[ "$s" == *[$'\x01'-$'\x1f'$'\x7f']* ]]; then
            local c hex
            for c in $'\x01' $'\x02' $'\x03' $'\x04' $'\x05' $'\x06' $'\x07' $'\x08' \
                     $'\x0b' $'\x0c' $'\x0e' $'\x0f' $'\x10' $'\x11' $'\x12' $'\x13' \
                     $'\x14' $'\x15' $'\x16' $'\x17' $'\x18' $'\x19' $'\x1a' $'\x1b' \
                     $'\x1c' $'\x1d' $'\x1e' $'\x1f' $'\x7f'; do
                if [[ "$s" == *"$c"* ]]; then
                    printf -v hex '\\x%02x' "'$c"
                    s="${s//"$c"/$hex}"
                fi
            done
        fi
        REPLY="$s"
    }

    __waddle_urlencode_path() {
        emulate -L zsh
        setopt NO_MULTIBYTE
        local raw="$1"
        local i ch hex
        local out=""
        for (( i = 1; i <= ${#raw}; i++ )); do
            ch="${raw[i]}"
            case "$ch" in
                [a-zA-Z0-9.~_/-])
                    out+="$ch"
                    ;;
                *)
                    printf -v hex '%%%02X' $(( #ch ))
                    out+="$hex"
                    ;;
            esac
        done
        REPLY="$out"
    }

    __waddle_emit_osc7() {
        emulate -L zsh
        local current_pwd="${PWD:-}"
        if [[ -n "$current_pwd" ]]; then
            __waddle_urlencode_path "$current_pwd"
            printf '\033]7;file://%s%s\007' "${HOST:-localhost}" "$REPLY"
        fi
    }

    __waddle_precmd_start() {
        local __waddle_status=$?
        emulate -L zsh
        if [[ -n "${__waddle_cmd_started:-}" ]]; then
            printf '\033]133;D;%s\007' "$__waddle_status"
            __waddle_cmd_started=""
        fi
        __waddle_emit_osc7
        return "$__waddle_status"
    }

    __waddle_precmd_end() {
        local __waddle_status=$?
        emulate -L zsh
        local __waddle_a=$'%{\033]133;A\007%}'
        local __waddle_b=$'%{\033]133;B\007%}'
        if [[ "${PROMPT:-}" != *"133;A"* ]]; then
            PROMPT="${__waddle_a}${PROMPT:-}"
        fi
        if [[ "${PROMPT:-}" != *"133;B"* ]]; then
            PROMPT="${PROMPT:-}${__waddle_b}"
        fi
        return "$__waddle_status"
    }

    __waddle_preexec() {
        emulate -L zsh
        local cmd="${1:-}"
        __waddle_escape_633 "$cmd"
        if [[ -n "${__waddle_osc_nonce:-}" ]]; then
            printf '\033]633;E;%s;%s\007' "$REPLY" "$__waddle_osc_nonce"
        else
            printf '\033]633;E;%s\007' "$REPLY"
        fi
        printf '\033]133;C\007'
        __waddle_cmd_started="1"
    }

    __waddle_register_hooks() {
        emulate -L zsh
        typeset -ga precmd_functions preexec_functions
        if (( ${precmd_functions[(Ie)__waddle_precmd_start]} == 0 )); then
            precmd_functions=(__waddle_precmd_start "${precmd_functions[@]}")
        fi
        if (( ${precmd_functions[(Ie)__waddle_precmd_end]} == 0 )); then
            precmd_functions+=(__waddle_precmd_end)
        fi
        if (( ${preexec_functions[(Ie)__waddle_preexec]} == 0 )); then
            preexec_functions+=(__waddle_preexec)
        fi
    }
    __waddle_register_hooks
    unfunction __waddle_register_hooks
fi
"#;

/// Fish 対話シェル用 Shell Integration スクリプト（Step 1.5 / §4.5 / D-P0-01 / D-P0-02 / D-P0-03 準拠）
/// - `fish --init-command "test -r waddle.fish; and source waddle.fish"` で読み込まれ、ユーザー `config.fish` を変更しない（D-C2）。
/// - 非対話起動（`fish -c` 等）では即座に `WADDLE_OSC_NONCE` を消去して `return` する。
/// - D-P0-01（案 A）に従い、`status test-feature mark-prompt` 有効な Fish 4.0+ では標準 OSC 133/7 に委ねて `633;E` のみ補完出力し、
///   無効時・Fish 3.x では `fish_prompt` ラップ＋`fish_preexec`/`fish_postexec`＋`PWD` 監視で全マーカーを出力する。
pub const FISH_INTEGRATION_SCRIPT: &str = r#"# Waddle Shell Integration for Fish
if not status is-interactive
    set -e WADDLE_OSC_NONCE
    return 0
end

if test "$WADDLE_SHELL_INTEGRATION_PID" = "$fish_pid"
    set -e WADDLE_OSC_NONCE
    return 0
end
set -g WADDLE_SHELL_INTEGRATION_PID "$fish_pid"
set -g __waddle_osc_nonce "$WADDLE_OSC_NONCE"
set -e WADDLE_OSC_NONCE

function __waddle_escape_633 --argument-names s
    set -l out (
        string sub -l 16384 -- "$s" \
        | string replace -a '\\' '\\\\' \
        | string replace -a ';' '\x3b' \
        | string replace -a \r '\x0d' \
        | string replace -a \t '\x09' \
        | string join '\x0a'
    )
    if string match -qr '[\x01-\x1f\x7f]' -- "$out"
        for code in 01 02 03 04 05 06 07 08 0b 0c 0e 0f 10 11 12 13 14 15 16 17 18 19 1a 1b 1c 1d 1e 1f 7f
            set -l ch (printf "\\x$code")
            if string match -q "*$ch*" -- "$out"
                set out (string replace -a -- "$ch" "\\x$code" "$out")
            end
        end
    end
    printf '%s' "$out"
end

function __waddle_emit_633_e --argument-names cmd
    set -l esc (__waddle_escape_633 "$cmd")
    if test -n "$__waddle_osc_nonce"
        printf '\033]633;E;%s;%s\007' "$esc" "$__waddle_osc_nonce"
    else
        printf '\033]633;E;%s\007' "$esc"
    end
end

if status test-feature mark-prompt 2>/dev/null
    function __waddle_fish_preexec --on-event fish_preexec
        __waddle_emit_633_e "$argv[1]"
    end
else
    function __waddle_set_status --argument-names s
        return $s
    end

    function __waddle_emit_osc7 --on-variable PWD
        if test -n "$PWD"
            set -l encoded (string escape --style=url -- "$PWD" | string replace -a '%2F' '/')
            printf '\033]7;file://%s%s\007' "$hostname" "$encoded"
        end
    end

    if functions -q fish_prompt; and not functions -q __waddle_orig_fish_prompt
        functions -c fish_prompt __waddle_orig_fish_prompt
        function fish_prompt
            set -l last_status $status
            printf '\033]133;A\007'
            __waddle_set_status $last_status
            __waddle_orig_fish_prompt
            printf '\033]133;B\007'
        end
    end

    function __waddle_fish_preexec --on-event fish_preexec
        __waddle_emit_633_e "$argv[1]"
        printf '\033]133;C\007'
    end

    function __waddle_fish_postexec --on-event fish_postexec
        set -l st $status
        printf '\033]133;D;%s\007' "$st"
    end

    __waddle_emit_osc7
end
"#;

impl ShellScripts {
    /// 実運用向け組み込みスクリプト定義を返す（Step 1.3 Bash / Step 1.4 Zsh / Step 1.5 Fish 有効化済み）。
    pub const fn builtin() -> Self {
        Self {
            bash: Some(BASH_INTEGRATION_SCRIPT),
            zsh_zshenv: Some(ZSH_ZSHENV_SCRIPT),
            zsh_zprofile: Some(ZSH_ZPROFILE_SCRIPT),
            zsh_zshrc: Some(ZSH_ZSHRC_SCRIPT),
            fish: Some(FISH_INTEGRATION_SCRIPT),
        }
    }
}

/// `~/.config/waddle/shell-integration/` 配下のスクリプト配置と起動計画を管理する。
/// D-C2 に従い、ユーザーの `.bashrc` / `.zshrc` / `config.fish` 等は一切変更しない。
#[derive(Debug, Clone)]
pub struct ShellIntegrationManager {
    base_dir: PathBuf,
    scripts: ShellScripts,
}

impl Default for ShellIntegrationManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ShellIntegrationManager {
    pub fn new() -> Self {
        let base_dir = dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("waddle")
            .join("shell-integration");
        Self {
            base_dir,
            scripts: ShellScripts::builtin(),
        }
    }

    pub fn with_base_dir(base_dir: PathBuf) -> Self {
        Self {
            base_dir,
            scripts: ShellScripts::builtin(),
        }
    }

    pub fn with_base_dir_and_scripts(base_dir: PathBuf, scripts: ShellScripts) -> Self {
        Self { base_dir, scripts }
    }

    /// シェルパスまたはコマンド名から対応シェル種別を判定する。
    pub fn detect_shell_kind(shell_cmd: &str) -> ShellKind {
        let trimmed = shell_cmd.trim();
        if trimmed.is_empty() {
            return ShellKind::Unsupported;
        }
        let file_name = Path::new(trimmed)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(trimmed);
        let normalized = file_name.trim_start_matches('-').to_ascii_lowercase();
        match normalized.as_str() {
            "bash" => ShellKind::Bash,
            "zsh" => ShellKind::Zsh,
            "fish" => ShellKind::Fish,
            _ => ShellKind::Unsupported,
        }
    }

    /// PTY 起動単位の 128bit ランダム `nonce`（32 桁小文字 16 進数）を生成する（D-P0-03）。
    pub fn generate_nonce() -> String {
        Uuid::new_v4().simple().to_string()
    }

    pub fn script_dir(&self) -> &Path {
        &self.base_dir
    }

    pub fn bash_script_path(&self) -> PathBuf {
        self.base_dir.join("waddle.bash")
    }

    pub fn zsh_zdotdir_path(&self) -> PathBuf {
        self.base_dir.join("zdotdir")
    }

    pub fn fish_script_path(&self) -> PathBuf {
        self.base_dir.join("waddle.fish")
    }

    /// 指定シェルのスクリプトを安全に配置する。
    /// スクリプト未登録時は `Ok(false)` を返し、ディレクトリ・ファイルは作成しない。
    pub fn deploy_scripts_for(&self, kind: ShellKind) -> Result<bool, String> {
        match kind {
            ShellKind::Bash => {
                let Some(content) = self.scripts.bash else {
                    return Ok(false);
                };
                ensure_secure_dir(&self.base_dir)?;
                write_secure_script(&self.bash_script_path(), content)?;
                Ok(true)
            }
            ShellKind::Zsh => {
                let (Some(zshenv), Some(zprofile), Some(zshrc)) = (
                    self.scripts.zsh_zshenv,
                    self.scripts.zsh_zprofile,
                    self.scripts.zsh_zshrc,
                ) else {
                    return Ok(false);
                };
                ensure_secure_dir(&self.base_dir)?;
                let zdotdir = self.zsh_zdotdir_path();
                ensure_secure_dir(&zdotdir)?;
                write_secure_script(&zdotdir.join(".zshenv"), zshenv)?;
                write_secure_script(&zdotdir.join(".zprofile"), zprofile)?;
                write_secure_script(&zdotdir.join(".zshrc"), zshrc)?;
                Ok(true)
            }
            ShellKind::Fish => {
                let Some(content) = self.scripts.fish else {
                    return Ok(false);
                };
                ensure_secure_dir(&self.base_dir)?;
                write_secure_script(&self.fish_script_path(), content)?;
                Ok(true)
            }
            ShellKind::Unsupported => Ok(false),
        }
    }

    /// シェル起動時に使用する注入計画を生成する。
    /// 配置エラー時・スクリプト未登録時もパニックせず、素の通常起動へフォールバックする。
    pub fn prepare_launch(&self, shell_cmd: &str, mode: ShellIntegrationMode) -> ShellLaunchPlan {
        let is_login = shell_cmd.trim().starts_with('-');
        self.prepare_launch_with_login(shell_cmd, mode, is_login)
    }

    /// ログインシェル指定の有無を含めて注入計画を生成する。
    /// Bash で `is_login == true` の場合は `-l` と `--init-file` の非互換を避けるため
    /// `WADDLE_LOGIN_SHELL=1` を渡し、`waddle.bash` 内でログインプロファイルを再現する。
    pub fn prepare_launch_with_login(
        &self,
        shell_cmd: &str,
        mode: ShellIntegrationMode,
        is_login: bool,
    ) -> ShellLaunchPlan {
        let shell_kind = Self::detect_shell_kind(shell_cmd);
        let script_dir_str = self.base_dir.to_string_lossy().to_string();

        if mode == ShellIntegrationMode::Off {
            return ShellLaunchPlan {
                args: Vec::new(),
                env_set: Vec::new(),
                env_remove: Vec::new(),
                nonce: None,
                status: ShellIntegrationStatus {
                    mode,
                    shell_kind,
                    state: ShellIntegrationState::Disabled,
                    script_dir: Some(script_dir_str),
                    reason: Some("Shell integration is disabled in settings".to_string()),
                },
            };
        }

        if shell_kind == ShellKind::Unsupported {
            return ShellLaunchPlan {
                args: Vec::new(),
                env_set: Vec::new(),
                env_remove: Vec::new(),
                nonce: None,
                status: ShellIntegrationStatus {
                    mode,
                    shell_kind,
                    state: ShellIntegrationState::Unsupported,
                    script_dir: Some(script_dir_str),
                    reason: Some(format!("Unsupported shell for integration: {}", shell_cmd)),
                },
            };
        }

        match self.deploy_scripts_for(shell_kind) {
            Ok(false) => ShellLaunchPlan {
                args: Vec::new(),
                env_set: Vec::new(),
                env_remove: Vec::new(),
                nonce: None,
                status: ShellIntegrationStatus {
                    mode,
                    shell_kind,
                    state: ShellIntegrationState::Fallback,
                    script_dir: Some(script_dir_str),
                    reason: Some(
                        "Shell integration script is not registered for this shell".to_string(),
                    ),
                },
            },
            Err(err) => ShellLaunchPlan {
                args: Vec::new(),
                env_set: Vec::new(),
                env_remove: Vec::new(),
                nonce: None,
                status: ShellIntegrationStatus {
                    mode,
                    shell_kind,
                    state: ShellIntegrationState::Fallback,
                    script_dir: Some(script_dir_str),
                    reason: Some(err),
                },
            },
            Ok(true) => {
                let nonce = Self::generate_nonce();
                let mut args = Vec::new();
                let mut env_set = vec![
                    ("WADDLE_SHELL_INTEGRATION".to_string(), "1".to_string()),
                    ("WADDLE_OSC_NONCE".to_string(), nonce.clone()),
                ];
                let mut env_remove = Vec::new();

                match shell_kind {
                    ShellKind::Bash => {
                        args.push("--init-file".to_string());
                        args.push(self.bash_script_path().to_string_lossy().to_string());
                        if is_login {
                            env_set.push(("WADDLE_LOGIN_SHELL".to_string(), "1".to_string()));
                        }
                    }
                    ShellKind::Zsh => {
                        let wrap_zdotdir = self.zsh_zdotdir_path().to_string_lossy().to_string();
                        if let Ok(orig_zdotdir) = std::env::var("ZDOTDIR") {
                            if orig_zdotdir != wrap_zdotdir {
                                env_set.push(("WADDLE_ORIG_ZDOTDIR".to_string(), orig_zdotdir));
                            } else {
                                env_remove.push("WADDLE_ORIG_ZDOTDIR".to_string());
                            }
                        } else {
                            env_remove.push("WADDLE_ORIG_ZDOTDIR".to_string());
                        }
                        env_set.push(("WADDLE_WRAP_ZDOTDIR".to_string(), wrap_zdotdir.clone()));
                        env_set.push(("ZDOTDIR".to_string(), wrap_zdotdir));
                        if is_login && !shell_cmd.trim().starts_with('-') {
                            args.push("-l".to_string());
                        }
                    }
                    ShellKind::Fish => {
                        if is_login && !shell_cmd.trim().starts_with('-') {
                            args.push("-l".to_string());
                        }
                        let escaped_path = self
                            .fish_script_path()
                            .to_string_lossy()
                            .replace('\'', "\\'");
                        args.push("--init-command".to_string());
                        args.push(format!("test -r '{p}'; and source '{p}'", p = escaped_path));
                    }
                    ShellKind::Unsupported => {}
                }

                ShellLaunchPlan {
                    args,
                    env_set,
                    env_remove,
                    nonce: Some(nonce),
                    status: ShellIntegrationStatus {
                        mode,
                        shell_kind,
                        state: ShellIntegrationState::Active,
                        script_dir: Some(script_dir_str),
                        reason: None,
                    },
                }
            }
        }
    }

    /// ディスク書込や nonce 生成を伴わずに現在設定と対象シェルから有効状態を算出する。
    pub fn effective_status(
        &self,
        shell_cmd: &str,
        mode: ShellIntegrationMode,
    ) -> ShellIntegrationStatus {
        let shell_kind = Self::detect_shell_kind(shell_cmd);
        let script_dir = Some(self.base_dir.to_string_lossy().to_string());

        if mode == ShellIntegrationMode::Off {
            return ShellIntegrationStatus {
                mode,
                shell_kind,
                state: ShellIntegrationState::Disabled,
                script_dir,
                reason: Some("Shell integration is disabled in settings".to_string()),
            };
        }

        if shell_kind == ShellKind::Unsupported {
            return ShellIntegrationStatus {
                mode,
                shell_kind,
                state: ShellIntegrationState::Unsupported,
                script_dir,
                reason: Some(format!("Unsupported shell for integration: {}", shell_cmd)),
            };
        }

        let has_script = match shell_kind {
            ShellKind::Bash => self.scripts.bash.is_some(),
            ShellKind::Zsh => {
                self.scripts.zsh_zshenv.is_some()
                    && self.scripts.zsh_zprofile.is_some()
                    && self.scripts.zsh_zshrc.is_some()
            }
            ShellKind::Fish => self.scripts.fish.is_some(),
            ShellKind::Unsupported => false,
        };

        if !has_script {
            return ShellIntegrationStatus {
                mode,
                shell_kind,
                state: ShellIntegrationState::Fallback,
                script_dir,
                reason: Some(
                    "Shell integration script is not registered for this shell".to_string(),
                ),
            };
        }

        ShellIntegrationStatus {
            mode,
            shell_kind,
            state: ShellIntegrationState::Active,
            script_dir,
            reason: None,
        }
    }
}

fn ensure_not_symlink(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(format!(
            "Refusing symlink path in shell integration directory: {}",
            path.display()
        )),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Failed to inspect path {}: {}", path.display(), e)),
    }
}

fn ensure_secure_dir(dir: &Path) -> Result<(), String> {
    if let Some(parent) = dir.parent() {
        ensure_not_symlink(parent)?;
    }
    ensure_not_symlink(dir)?;
    if !dir.exists() {
        fs::create_dir_all(dir)
            .map_err(|e| format!("Failed to create shell integration dir: {}", e))?;
    }
    #[cfg(unix)]
    {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("Failed to set 0700 permissions on dir: {}", e))?;
    }
    Ok(())
}

fn write_secure_script(path: &Path, content: &str) -> Result<(), String> {
    ensure_not_symlink(path)?;
    if let Ok(existing) = fs::read_to_string(path) {
        if existing == content {
            #[cfg(unix)]
            {
                let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
            }
            return Ok(());
        }
    }
    fs::write(path, content).map_err(|e| format!("Failed to write shell script: {}", e))?;
    #[cfg(unix)]
    {
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("Failed to set 0600 permissions on script: {}", e))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mock_scripts() -> ShellScripts {
        ShellScripts {
            bash: Some("# mock waddle.bash\n"),
            zsh_zshenv: Some("# mock .zshenv\n"),
            zsh_zprofile: Some("# mock .zprofile\n"),
            zsh_zshrc: Some("# mock .zshrc\n"),
            fish: Some("# mock waddle.fish\n"),
        }
    }

    fn temp_test_dir(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "waddle_shell_int_test_{}_{}",
            label,
            Uuid::new_v4().simple()
        ))
    }

    #[test]
    fn test_detect_shell_kind_variants() {
        assert_eq!(
            ShellIntegrationManager::detect_shell_kind("/bin/bash"),
            ShellKind::Bash
        );
        assert_eq!(
            ShellIntegrationManager::detect_shell_kind("/usr/bin/zsh"),
            ShellKind::Zsh
        );
        assert_eq!(
            ShellIntegrationManager::detect_shell_kind("/usr/bin/fish"),
            ShellKind::Fish
        );
        assert_eq!(
            ShellIntegrationManager::detect_shell_kind("-zsh"),
            ShellKind::Zsh
        );
        assert_eq!(
            ShellIntegrationManager::detect_shell_kind("/bin/sh"),
            ShellKind::Unsupported
        );
        assert_eq!(
            ShellIntegrationManager::detect_shell_kind("nu"),
            ShellKind::Unsupported
        );
        assert_eq!(
            ShellIntegrationManager::detect_shell_kind("  "),
            ShellKind::Unsupported
        );
    }

    #[test]
    fn test_shell_integration_mode_default_and_serde() {
        assert_eq!(ShellIntegrationMode::default(), ShellIntegrationMode::Auto);
        assert_eq!(
            serde_json::to_string(&ShellIntegrationMode::Auto).unwrap(),
            "\"auto\""
        );
        assert_eq!(
            serde_json::to_string(&ShellIntegrationMode::Off).unwrap(),
            "\"off\""
        );
        let parsed_off: ShellIntegrationMode = serde_json::from_str("\"off\"").unwrap();
        assert_eq!(parsed_off, ShellIntegrationMode::Off);
    }

    #[test]
    fn test_prepare_launch_off_returns_disabled() {
        let dir = temp_test_dir("off");
        let mgr = ShellIntegrationManager::with_base_dir_and_scripts(dir.clone(), mock_scripts());
        let plan = mgr.prepare_launch("/usr/bin/bash", ShellIntegrationMode::Off);

        assert!(plan.args.is_empty());
        assert!(plan.env_set.is_empty());
        assert!(plan.nonce.is_none());
        assert_eq!(plan.status.mode, ShellIntegrationMode::Off);
        assert_eq!(plan.status.shell_kind, ShellKind::Bash);
        assert_eq!(plan.status.state, ShellIntegrationState::Disabled);
        assert!(!dir.exists());
    }

    #[test]
    fn test_prepare_launch_unsupported_shell() {
        let dir = temp_test_dir("unsupported");
        let mgr = ShellIntegrationManager::with_base_dir_and_scripts(dir.clone(), mock_scripts());
        let plan = mgr.prepare_launch("/bin/dash", ShellIntegrationMode::Auto);

        assert!(plan.args.is_empty());
        assert!(plan.env_set.is_empty());
        assert!(plan.nonce.is_none());
        assert_eq!(plan.status.shell_kind, ShellKind::Unsupported);
        assert_eq!(plan.status.state, ShellIntegrationState::Unsupported);
        assert!(!dir.exists());
    }

    #[test]
    fn test_prepare_launch_unregistered_falls_back_safely() {
        let dir = temp_test_dir("unregistered_fallback");
        let mgr = ShellIntegrationManager::with_base_dir_and_scripts(
            dir.clone(),
            ShellScripts::default(),
        );
        let plan = mgr.prepare_launch("/usr/bin/fish", ShellIntegrationMode::Auto);

        assert!(plan.args.is_empty());
        assert!(plan.env_set.is_empty());
        assert!(plan.nonce.is_none());
        assert_eq!(plan.status.shell_kind, ShellKind::Fish);
        assert_eq!(plan.status.state, ShellIntegrationState::Fallback);
        assert!(!dir.exists());
    }

    #[test]
    fn test_prepare_launch_bash_deploys_and_builds_init_file_args() {
        let dir = temp_test_dir("bash");
        let mgr = ShellIntegrationManager::with_base_dir_and_scripts(dir.clone(), mock_scripts());
        let plan = mgr.prepare_launch("/usr/bin/bash", ShellIntegrationMode::Auto);

        assert_eq!(plan.status.state, ShellIntegrationState::Active);
        assert_eq!(plan.args.len(), 2);
        assert_eq!(plan.args[0], "--init-file");
        assert_eq!(plan.args[1], mgr.bash_script_path().to_string_lossy());

        let nonce = plan.nonce.expect("nonce should be generated");
        assert_eq!(nonce.len(), 32);
        assert!(nonce.chars().all(|c| c.is_ascii_hexdigit()));
        assert!(plan
            .env_set
            .contains(&("WADDLE_SHELL_INTEGRATION".to_string(), "1".to_string())));
        assert!(plan
            .env_set
            .contains(&("WADDLE_OSC_NONCE".to_string(), nonce)));

        #[cfg(unix)]
        {
            let dir_mode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
            let file_mode = fs::metadata(mgr.bash_script_path())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(dir_mode, 0o700);
            assert_eq!(file_mode, 0o600);
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_prepare_launch_zsh_deploys_zdotdir_and_env() {
        let dir = temp_test_dir("zsh");
        let mgr = ShellIntegrationManager::with_base_dir_and_scripts(dir.clone(), mock_scripts());
        let plan = mgr.prepare_launch("/usr/bin/zsh", ShellIntegrationMode::Auto);

        assert_eq!(plan.status.state, ShellIntegrationState::Active);
        assert!(plan.args.is_empty());
        let expected_zdotdir = mgr.zsh_zdotdir_path().to_string_lossy().to_string();
        assert!(plan
            .env_set
            .contains(&("ZDOTDIR".to_string(), expected_zdotdir.clone())));
        assert!(plan
            .env_set
            .contains(&("WADDLE_WRAP_ZDOTDIR".to_string(), expected_zdotdir)));
        assert!(mgr.zsh_zdotdir_path().join(".zshenv").is_file());
        assert!(mgr.zsh_zdotdir_path().join(".zprofile").is_file());
        assert!(mgr.zsh_zdotdir_path().join(".zshrc").is_file());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_prepare_launch_fish_deploys_init_command_and_escapes_quotes() {
        let dir = temp_test_dir("fish's");
        let mgr = ShellIntegrationManager::with_base_dir_and_scripts(dir.clone(), mock_scripts());
        let plan = mgr.prepare_launch("/usr/bin/fish", ShellIntegrationMode::Auto);

        assert_eq!(plan.status.state, ShellIntegrationState::Active);
        assert_eq!(plan.args.len(), 2);
        assert_eq!(plan.args[0], "--init-command");
        assert!(plan.args[1].contains("\\'"));
        assert!(plan.args[1].starts_with("test -r '"));
        assert!(mgr.fish_script_path().is_file());

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn test_prepare_launch_rejects_symlink_base_dir_and_falls_back() {
        let target = temp_test_dir("sym_target");
        let link = temp_test_dir("sym_link");
        fs::create_dir_all(&target).unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let mgr = ShellIntegrationManager::with_base_dir_and_scripts(link.clone(), mock_scripts());
        let plan = mgr.prepare_launch("/usr/bin/bash", ShellIntegrationMode::Auto);

        assert_eq!(plan.status.state, ShellIntegrationState::Fallback);
        assert!(plan.args.is_empty());
        assert!(plan.nonce.is_none());
        assert!(plan
            .status
            .reason
            .as_deref()
            .unwrap_or("")
            .contains("symlink"));

        let _ = fs::remove_file(&link);
        let _ = fs::remove_dir_all(&target);
    }

    #[test]
    fn test_effective_status_does_not_create_dir() {
        let dir = temp_test_dir("effective");
        let mgr = ShellIntegrationManager::with_base_dir_and_scripts(dir.clone(), mock_scripts());
        let status = mgr.effective_status("/usr/bin/zsh", ShellIntegrationMode::Auto);

        assert_eq!(status.state, ShellIntegrationState::Active);
        assert_eq!(status.shell_kind, ShellKind::Zsh);
        assert!(!dir.exists());
    }

    #[test]
    fn test_builtin_bash_launch_is_active_and_deploys_script() {
        let dir = temp_test_dir("builtin_bash");
        let mgr = ShellIntegrationManager::with_base_dir(dir.clone());
        let plan = mgr.prepare_launch("/usr/bin/bash", ShellIntegrationMode::Auto);

        assert_eq!(plan.status.state, ShellIntegrationState::Active);
        assert_eq!(plan.status.shell_kind, ShellKind::Bash);
        assert_eq!(plan.args.len(), 2);
        assert_eq!(plan.args[0], "--init-file");
        assert!(mgr.bash_script_path().is_file());
        #[cfg(unix)]
        {
            let file_mode = fs::metadata(mgr.bash_script_path())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(file_mode, 0o600);
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_bash_login_launch_sets_waddle_login_shell_env() {
        let dir = temp_test_dir("bash_login_plan");
        let mgr = ShellIntegrationManager::with_base_dir(dir.clone());
        let plan = mgr.prepare_launch_with_login("/usr/bin/bash", ShellIntegrationMode::Auto, true);

        assert_eq!(plan.status.state, ShellIntegrationState::Active);
        assert!(!plan.args.contains(&"-l".to_string()));
        assert!(!plan.args.contains(&"--login".to_string()));
        assert!(plan
            .env_set
            .contains(&("WADDLE_LOGIN_SHELL".to_string(), "1".to_string())));

        let _ = fs::remove_dir_all(&dir);
    }

    fn spawn_shell_pty_and_run(
        shell_path: &str,
        plan: &ShellLaunchPlan,
        isolated_home: &Path,
        extra_env: &[(&str, &str)],
        commands: &[&str],
    ) -> String {
        use portable_pty::{native_pty_system, CommandBuilder, PtySize};
        use std::io::{Read, Write};
        use std::sync::mpsc;
        use std::time::{Duration, Instant};

        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: 24,
                cols: 120,
                pixel_width: 0,
                pixel_height: 0,
            })
            .expect("openpty should succeed");

        let mut cmd = CommandBuilder::new(shell_path);
        cmd.cwd(isolated_home);
        cmd.env("HOME", isolated_home);
        cmd.env("XDG_CONFIG_HOME", isolated_home.join(".config"));
        cmd.env("XDG_DATA_HOME", isolated_home.join(".local/share"));
        cmd.env("XDG_CACHE_HOME", isolated_home.join(".cache"));
        cmd.env("TERM", "xterm-256color");
        cmd.env("LANG", "C.UTF-8");
        for key in [
            "PROMPT_COMMAND",
            "ZDOTDIR",
            "WADDLE_ORIG_ZDOTDIR",
            "WADDLE_WRAP_ZDOTDIR",
            "WADDLE_OSC_NONCE",
            "WADDLE_SHELL_INTEGRATION",
            "WADDLE_SHELL_INTEGRATION_PID",
            "WADDLE_LOGIN_SHELL",
        ] {
            cmd.env_remove(key);
        }
        for arg in &plan.args {
            cmd.arg(arg);
        }
        for (k, v) in &plan.env_set {
            cmd.env(k, v);
        }
        for k in &plan.env_remove {
            cmd.env_remove(k);
        }
        for (k, v) in extra_env {
            cmd.env(k, v);
        }

        let mut child = pair
            .slave
            .spawn_command(cmd)
            .expect("shell should spawn in PTY");
        drop(pair.slave);

        let mut reader = pair.master.try_clone_reader().unwrap();
        let mut writer = pair.master.take_writer().unwrap();

        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                if tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });

        let respond_queries = |chunk: &[u8], w: &mut Box<dyn Write + Send>| {
            if chunk.windows(3).any(|win| win == b"\x1b[c")
                || chunk.windows(4).any(|win| win == b"\x1b[0c")
            {
                let _ = w.write_all(b"\x1b[?62;22c");
                let _ = w.flush();
            }
            if chunk.windows(5).any(|win| win == b"\x1b[>0q") {
                let _ = w.write_all(b"\x1bP>|Waddle 0.1\x1b\\");
                let _ = w.flush();
            }
            if chunk.windows(4).any(|win| win == b"\x1b[5n") {
                let _ = w.write_all(b"\x1b[0n");
                let _ = w.flush();
            }
            if chunk.windows(4).any(|win| win == b"\x1b[6n") {
                let _ = w.write_all(b"\x1b[1;1R");
                let _ = w.flush();
            }
            if chunk.windows(5).any(|win| win == b"\x1b]11;?") {
                let _ = w.write_all(b"\x1b]11;rgb:1e1e/1e1e/2e2e\x1b\\");
                let _ = w.flush();
            }
        };

        let mut collected = String::new();
        let prompt_ready =
            |buf: &str| buf.contains("\x1b]133;B\x07") || buf.contains("\x1b]133;B\x1b\\");
        let deadline = Instant::now() + Duration::from_secs(3);
        while !prompt_ready(&collected) && Instant::now() < deadline {
            let rem = deadline.saturating_duration_since(Instant::now());
            if let Ok(bytes) = rx.recv_timeout(rem.min(Duration::from_millis(50))) {
                respond_queries(&bytes, &mut writer);
                collected.push_str(&String::from_utf8_lossy(&bytes));
            }
        }

        for line in commands {
            writer.write_all(line.as_bytes()).unwrap();
            writer.write_all(b"\n").unwrap();
            writer.flush().unwrap();
            std::thread::sleep(Duration::from_millis(220));
            while let Ok(bytes) = rx.try_recv() {
                respond_queries(&bytes, &mut writer);
                collected.push_str(&String::from_utf8_lossy(&bytes));
            }
        }

        writer.write_all(b"exit\n").unwrap();
        writer.flush().unwrap();
        let drain_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < drain_deadline {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(bytes) => {
                    respond_queries(&bytes, &mut writer);
                    collected.push_str(&String::from_utf8_lossy(&bytes));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if let Ok(Some(_)) = child.try_wait() {
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        collected
    }

    #[cfg(unix)]
    #[test]
    fn test_bash_real_pty_osc_133_osc_7_and_bashrc_preservation() {
        if !Path::new("/usr/bin/bash").is_file() {
            return;
        }

        let dir = temp_test_dir("bash_real_pty");
        let fake_home = dir.join("home");
        let special_dir = fake_home.join("my dir 日本語");
        fs::create_dir_all(&special_dir).unwrap();
        fs::write(
            fake_home.join(".bashrc"),
            r#"
USER_RC_LOADED=yes
USER_PC_COUNT=0
__user_pc() {
    USER_PC_COUNT=$((USER_PC_COUNT + 1))
}
PROMPT_COMMAND=('__user_pc')
PS1="WADDLE_TEST$ "
"#,
        )
        .unwrap();

        let mgr = ShellIntegrationManager::with_base_dir(dir.join("cfg"));
        let plan = mgr.prepare_launch("/usr/bin/bash", ShellIntegrationMode::Auto);
        assert_eq!(plan.status.state, ShellIntegrationState::Active);

        let output = spawn_shell_pty_and_run(
            "/usr/bin/bash",
            &plan,
            &fake_home,
            &[],
            &[
                "",
                "echo \"RC=$USER_RC_LOADED PC=$USER_PC_COUNT\"",
                "false",
                "cd \"$HOME/my dir 日本語\"",
                "printenv WADDLE_OSC_NONCE >/dev/null && printf 'LEAK_%s\\n' 'YES' || printf 'LEAK_%s\\n' 'NO'",
                "bash --norc --noprofile -i -c 'printf \"NEST_%s\\n\" \"${WADDLE_SHELL_INTEGRATION_PID:-none}\"'",
            ],
        );

        // Prompt markers & zero spurious D on initial prompt
        assert!(output.contains("\x1b]133;A\x07"));
        assert!(output.contains("\x1b]133;B\x07"));
        assert_eq!(
            output.matches("\x1b]133;A\x07").count(),
            output.matches("\x1b]133;B\x07").count()
        );
        assert!(!output.contains("WADDLE_TEST$ \x1b]133;B\x07WADDLE_TEST$"));

        // Preserved .bashrc and array PROMPT_COMMAND execution + OSC 133 C/D
        assert!(output.contains("RC=yes PC="));
        assert!(output.contains("\x1b]133;C\x07"));
        assert!(output.contains("\x1b]133;D;0\x07"));
        assert!(output.contains("\x1b]133;D;1\x07"));

        // OSC 7 URL encoding for space and Japanese UTF-8
        assert!(output.contains("my%20dir%20%E6%97%A5%E6%9C%AC%E8%AA%9E\x07"));

        // Nonce must not leak to child process environment, and nested shell must not re-inject
        assert!(output.contains("LEAK_NO"));
        assert!(!output.contains("LEAK_YES"));
        assert!(output.contains("NEST_none"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn test_bash_login_shell_reproduces_bash_profile() {
        if !Path::new("/usr/bin/bash").is_file() {
            return;
        }

        let dir = temp_test_dir("bash_login_pty");
        let fake_home = dir.join("home");
        fs::create_dir_all(&fake_home).unwrap();
        fs::write(
            fake_home.join(".bash_profile"),
            "LOGIN_PROFILE_LOADED=yes\nPS1='LOGIN$ '\n",
        )
        .unwrap();

        let mgr = ShellIntegrationManager::with_base_dir(dir.join("cfg"));
        let plan = mgr.prepare_launch_with_login("/usr/bin/bash", ShellIntegrationMode::Auto, true);
        let output = spawn_shell_pty_and_run(
            "/usr/bin/bash",
            &plan,
            &fake_home,
            &[],
            &["echo \"LP=$LOGIN_PROFILE_LOADED\""],
        );

        assert!(output.contains("LP=yes"));
        assert!(output.contains("\x1b]133;D;0\x07"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_builtin_zsh_launch_is_active_and_deploys_zdotdir_scripts() {
        let dir = temp_test_dir("builtin_zsh");
        let mgr = ShellIntegrationManager::with_base_dir(dir.clone());
        let plan = mgr.prepare_launch("/usr/bin/zsh", ShellIntegrationMode::Auto);

        assert_eq!(plan.status.state, ShellIntegrationState::Active);
        assert_eq!(plan.status.shell_kind, ShellKind::Zsh);
        assert!(plan.args.is_empty());

        let zdotdir = mgr.zsh_zdotdir_path();
        assert!(zdotdir.join(".zshenv").is_file());
        assert!(zdotdir.join(".zprofile").is_file());
        assert!(zdotdir.join(".zshrc").is_file());
        #[cfg(unix)]
        {
            let dir_mode = fs::metadata(&zdotdir).unwrap().permissions().mode() & 0o777;
            assert_eq!(dir_mode, 0o700);
            for file in [".zshenv", ".zprofile", ".zshrc"] {
                let file_mode = fs::metadata(zdotdir.join(file))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777;
                assert_eq!(file_mode, 0o600);
            }
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn test_zsh_real_pty_osc_133_633e_osc_7_and_zshrc_preservation() {
        if !Path::new("/usr/bin/zsh").is_file() {
            return;
        }

        let dir = temp_test_dir("zsh_real_pty");
        let fake_home = dir.join("home");
        let special_dir = fake_home.join("my dir 日本語");
        fs::create_dir_all(&special_dir).unwrap();
        fs::write(fake_home.join(".zshenv"), "USER_ZSHENV_LOADED=yes\n").unwrap();
        fs::write(
            fake_home.join(".zshrc"),
            r#"
setopt KSH_ARRAYS
USER_ZSHRC_LOADED=yes
USER_LAST_STATUS=unset
__user_precmd() {
    USER_LAST_STATUS=$?
    PROMPT="WADDLE_ZSH$ "
}
precmd_functions+=(__user_precmd)
PROMPT="WADDLE_ZSH$ "
"#,
        )
        .unwrap();

        let mgr = ShellIntegrationManager::with_base_dir(dir.join("cfg"));
        let plan = mgr.prepare_launch("/usr/bin/zsh", ShellIntegrationMode::Auto);
        assert_eq!(plan.status.state, ShellIntegrationState::Active);
        let nonce = plan.nonce.clone().expect("zsh launch should set nonce");

        let output = spawn_shell_pty_and_run(
            "/usr/bin/zsh",
            &plan,
            &fake_home,
            &[],
            &[
                "",
                "printf 'ENV=%s|RC=%s\\n' \"$USER_ZSHENV_LOADED\" \"$USER_ZSHRC_LOADED\"",
                "false",
                "printf 'LAST_ST=%s\\n' \"$USER_LAST_STATUS\"",
                "printf 'a;b\\\\c 日本語\\n'",
                "cd \"$HOME/my dir 日本語\"",
                "printf 'ZD=%s|LEAK=%s\\n' \"${ZDOTDIR:-unset}\" \"${WADDLE_OSC_NONCE:-no}:${WADDLE_WRAP_ZDOTDIR:-no}:${WADDLE_ORIG_ZDOTDIR:-no}\"",
                "zsh -i -c 'printf \"NEST_%s\\n\" \"${WADDLE_SHELL_INTEGRATION_PID:-none}\"'",
            ],
        );

        // Prompt markers & balanced wrapping (no double prompt markers)
        assert!(output.contains("\x1b]133;A\x07"));
        assert!(output.contains("\x1b]133;B\x07"));
        assert_eq!(
            output.matches("\x1b]133;A\x07").count(),
            output.matches("\x1b]133;B\x07").count()
        );

        // No spurious 133;D emitted before the first executed command's 133;C
        let first_c = output.find("\x1b]133;C\x07").expect("expected 133;C");
        let first_d = output.find("\x1b]133;D;").expect("expected 133;D");
        assert!(
            first_d > first_c,
            "133;D should not be emitted on initial/empty prompt before 133;C"
        );

        // User .zshenv / .zshrc preserved, user precmd received $? == 1 after `false`
        assert!(output.contains("ENV=yes|RC=yes"));
        assert!(output.contains("LAST_ST=1"));
        assert!(output.contains("\x1b]133;D;0\x07"));
        assert!(output.contains("\x1b]133;D;1\x07"));

        // OSC 633;E with escaped `;`, `\\`, UTF-8 and nonce emitted right before 133;C
        let expected_633_then_c = format!(
            "\x1b]633;E;printf 'a\\x3bb\\\\\\\\c 日本語\\\\n';{}\x07\x1b]133;C\x07",
            nonce
        );
        assert!(
            output.contains(&expected_633_then_c),
            "expected OSC 633;E followed by 133;C; output snippet: {:?}",
            &output[output.find("\x1b]633;E;").unwrap_or(0)..]
        );

        // OSC 7 URL encoding for space and Japanese UTF-8
        assert!(output.contains("my%20dir%20%E6%97%A5%E6%9C%AC%E8%AA%9E\x07"));

        // Immediate ZDOTDIR restore, zero Waddle var leakage, and no nested re-injection
        assert!(output.contains("ZD=unset|LEAK=no:no:no"));
        assert!(output.contains("NEST_none"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn test_zsh_real_pty_login_and_custom_zdotdir_order() {
        if !Path::new("/usr/bin/zsh").is_file() {
            return;
        }

        let dir = temp_test_dir("zsh_login_order");
        let fake_home = dir.join("home");
        let custom_zdotdir = fake_home.join("custom_zsh");
        let log_file = fake_home.join("startup.log");
        fs::create_dir_all(&custom_zdotdir).unwrap();

        fs::write(
            fake_home.join(".zshenv"),
            format!(
                "echo zshenv >> {:?}\nexport ZDOTDIR={:?}\n",
                log_file, custom_zdotdir
            ),
        )
        .unwrap();
        fs::write(
            custom_zdotdir.join(".zprofile"),
            format!("echo zprofile >> {:?}\n", log_file),
        )
        .unwrap();
        fs::write(
            custom_zdotdir.join(".zshrc"),
            format!("echo zshrc >> {:?}\nPROMPT='LOGIN_ZSH$ '\n", log_file),
        )
        .unwrap();
        fs::write(
            custom_zdotdir.join(".zlogin"),
            format!("echo zlogin >> {:?}\n", log_file),
        )
        .unwrap();
        fs::write(
            custom_zdotdir.join(".zlogout"),
            format!("echo zlogout >> {:?}\n", log_file),
        )
        .unwrap();

        let mgr = ShellIntegrationManager::with_base_dir(dir.join("cfg"));
        let plan = mgr.prepare_launch_with_login("/usr/bin/zsh", ShellIntegrationMode::Auto, true);
        assert!(plan.args.contains(&"-l".to_string()));

        let output = spawn_shell_pty_and_run(
            "/usr/bin/zsh",
            &plan,
            &fake_home,
            &[],
            &["printf 'CUR_ZD=%s\\n' \"${ZDOTDIR:-unset}\""],
        );

        let expected_cur_zd = format!("CUR_ZD={}", custom_zdotdir.display());
        assert!(output.contains(&expected_cur_zd));
        assert!(output.contains("\x1b]633;E;"));
        assert!(output.contains("\x1b]133;D;0\x07"));

        let log_contents = fs::read_to_string(&log_file).expect("startup.log should exist");
        let recorded: Vec<&str> = log_contents.lines().collect();
        assert_eq!(
            recorded,
            vec!["zshenv", "zprofile", "zshrc", "zlogin", "zlogout"]
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn test_zsh_non_interactive_dash_c_restores_zdotdir_and_skips_hooks() {
        if !Path::new("/usr/bin/zsh").is_file() {
            return;
        }

        let dir = temp_test_dir("zsh_dash_c");
        let fake_home = dir.join("home");
        fs::create_dir_all(&fake_home).unwrap();
        fs::write(fake_home.join(".zshenv"), "USER_ENV=yes\n").unwrap();

        let mgr = ShellIntegrationManager::with_base_dir(dir.join("cfg"));
        let plan = mgr.prepare_launch("/usr/bin/zsh", ShellIntegrationMode::Auto);

        let mut cmd = std::process::Command::new("/usr/bin/zsh");
        cmd.arg("-c");
        cmd.arg(
            "printf 'ZD=%s|NONCE=%s|ENV=%s\\n' \"${ZDOTDIR:-unset}\" \"${WADDLE_OSC_NONCE:-unset}\" \"${USER_ENV:-no}\"",
        );
        cmd.env("HOME", &fake_home);
        for key in [
            "ZDOTDIR",
            "WADDLE_ORIG_ZDOTDIR",
            "WADDLE_WRAP_ZDOTDIR",
            "WADDLE_OSC_NONCE",
            "WADDLE_SHELL_INTEGRATION_PID",
        ] {
            cmd.env_remove(key);
        }
        for (k, v) in &plan.env_set {
            cmd.env(k, v);
        }
        for k in &plan.env_remove {
            cmd.env_remove(k);
        }

        let out = cmd.output().expect("zsh -c should run");
        assert!(out.status.success());
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert_eq!(stdout.trim(), "ZD=unset|NONCE=unset|ENV=yes");
        assert!(!stdout.contains("\x1b]133;"));
        assert!(!stdout.contains("\x1b]633;"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_builtin_fish_launch_is_active_and_deploys_script() {
        let dir = temp_test_dir("builtin_fish");
        let mgr = ShellIntegrationManager::with_base_dir(dir.clone());
        let plan = mgr.prepare_launch("/usr/bin/fish", ShellIntegrationMode::Auto);

        assert_eq!(plan.status.state, ShellIntegrationState::Active);
        assert_eq!(plan.status.shell_kind, ShellKind::Fish);
        assert_eq!(plan.args.len(), 2);
        assert_eq!(plan.args[0], "--init-command");
        assert!(mgr.fish_script_path().is_file());
        #[cfg(unix)]
        {
            let file_mode = fs::metadata(mgr.fish_script_path())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(file_mode, 0o600);
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn test_fish_real_pty_default_mark_prompt_and_633e() {
        if !Path::new("/usr/bin/fish").is_file() {
            return;
        }

        let dir = temp_test_dir("fish_default_pty");
        let fake_home = dir.join("home");
        let special_dir = fake_home.join("my dir 日本語");
        let fish_cfg_dir = fake_home.join(".config").join("fish");
        fs::create_dir_all(&special_dir).unwrap();
        fs::create_dir_all(&fish_cfg_dir).unwrap();
        fs::write(
            fish_cfg_dir.join("config.fish"),
            "set -g USER_FISH_CFG loaded\n",
        )
        .unwrap();

        let mgr = ShellIntegrationManager::with_base_dir(dir.join("cfg"));
        let plan = mgr.prepare_launch("/usr/bin/fish", ShellIntegrationMode::Auto);
        assert_eq!(plan.status.state, ShellIntegrationState::Active);
        let nonce = plan.nonce.clone().expect("fish launch should set nonce");

        let output = spawn_shell_pty_and_run(
            "/usr/bin/fish",
            &plan,
            &fake_home,
            &[],
            &[
                "",
                "printf 'CFG_%s|LEAK_%s\\n' \"$USER_FISH_CFG\" (set -q WADDLE_OSC_NONCE; and printf YES; or printf NO)",
                "false",
                "printf 'a;b\\\\c 日本語\\n'",
                "cd \"$HOME/my dir 日本語\"",
                "fish --no-config -i -c 'set -q WADDLE_SHELL_INTEGRATION_PID; and printf \"NEST_%s\\n\" \"YES\"; or printf \"NEST_%s\\n\" \"NO\"'",
            ],
        );

        // Fish 4.0+ mark-prompt native OSC 133 markers (should NOT emit duplicate BEL 133;A)
        assert!(output.contains("\x1b]133;A;click_events=1\x1b\\"));
        assert!(output.contains("\x1b]133;B\x1b\\"));
        assert!(output.contains("\x1b]133;C;cmdline_url="));
        assert!(output.contains("\x1b]133;D;0\x1b\\"));
        assert!(output.contains("\x1b]133;D;1\x1b\\"));
        assert!(!output.contains("\x1b]133;A\x07"));

        // OSC 633;E with escaped `;`, `\\`, UTF-8, and nonce
        let expected_633 = format!(
            "\x1b]633;E;printf 'a\\x3bb\\\\\\\\c 日本語\\\\n';{}\x07",
            nonce
        );
        assert!(
            output.contains(&expected_633),
            "expected OSC 633;E payload with nonce; output={:?}",
            output
        );

        // OSC 7 URL encoding for space and Japanese UTF-8
        assert!(output.contains("my%20dir%20%E6%97%A5%E6%9C%AC%E8%AA%9E"));

        // User config preserved, nonce not leaked, nested fish not re-injected
        assert!(output.contains("CFG_loaded|LEAK_NO"));
        assert!(!output.contains("LEAK_YES"));
        assert!(output.contains("NEST_NO"));
        assert!(!output.contains("NEST_YES"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn test_fish_real_pty_no_mark_prompt_fallback_preserves_status() {
        if !Path::new("/usr/bin/fish").is_file() {
            return;
        }

        let dir = temp_test_dir("fish_fallback_pty");
        let fake_home = dir.join("home");
        let special_dir = fake_home.join("my dir 日本語");
        let fish_cfg_dir = fake_home.join(".config").join("fish");
        fs::create_dir_all(&special_dir).unwrap();
        fs::create_dir_all(&fish_cfg_dir).unwrap();
        fs::write(
            fish_cfg_dir.join("config.fish"),
            "function fish_prompt\n    set -l st $status\n    printf 'F[%s]> ' $st\nend\n",
        )
        .unwrap();

        let mgr = ShellIntegrationManager::with_base_dir(dir.join("cfg"));
        let mut plan = mgr.prepare_launch("/usr/bin/fish", ShellIntegrationMode::Auto);
        let nonce = plan.nonce.clone().expect("fish launch should set nonce");
        plan.args.insert(0, "--features=no-mark-prompt".to_string());

        let output = spawn_shell_pty_and_run(
            "/usr/bin/fish",
            &plan,
            &fake_home,
            &[],
            &[
                "",
                "false",
                "printf 'a;b\\\\c 日本語\\n'",
                "cd \"$HOME/my dir 日本語\"",
            ],
        );

        assert!(output.contains("\x1b]133;A\x07"));
        assert!(output.contains("\x1b]133;B\x07"));
        assert!(output.contains("\x1b]133;C\x07"));
        assert!(output.contains("\x1b]133;D;0\x07"));
        assert!(output.contains("\x1b]133;D;1\x07"));
        assert!(output.contains("F[1]> "));

        // No spurious 133;D before first 133;C
        let first_c = output.find("\x1b]133;C\x07").expect("expected 133;C");
        let first_d = output.find("\x1b]133;D;").expect("expected 133;D");
        assert!(first_d > first_c);

        // OSC 633;E emitted immediately before 133;C in fallback branch
        let expected_633_then_c = format!(
            "\x1b]633;E;printf 'a\\x3bb\\\\\\\\c 日本語\\\\n';{}\x07\x1b]133;C\x07",
            nonce
        );
        assert!(output.contains(&expected_633_then_c));

        // OSC 7 URL encoding for space and Japanese UTF-8
        assert!(output.contains("my%20dir%20%E6%97%A5%E6%9C%AC%E8%AA%9E\x07"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn test_fish_non_interactive_dash_c_clears_nonce_and_skips_hooks() {
        if !Path::new("/usr/bin/fish").is_file() {
            return;
        }

        let dir = temp_test_dir("fish_dash_c");
        let fake_home = dir.join("home");
        fs::create_dir_all(&fake_home).unwrap();

        let mgr = ShellIntegrationManager::with_base_dir(dir.join("cfg"));
        let plan = mgr.prepare_launch("/usr/bin/fish", ShellIntegrationMode::Auto);

        let mut cmd = std::process::Command::new("/usr/bin/fish");
        for arg in &plan.args {
            cmd.arg(arg);
        }
        cmd.arg("-c");
        cmd.arg(
            "printf 'NC=%s|NONCE=%s\\n' ok (set -q WADDLE_OSC_NONCE; and echo SET; or echo UNSET)",
        );
        cmd.env("HOME", &fake_home);
        cmd.env("XDG_CONFIG_HOME", fake_home.join(".config"));
        cmd.env("XDG_DATA_HOME", fake_home.join(".local/share"));
        cmd.env("XDG_CACHE_HOME", fake_home.join(".cache"));
        for (k, v) in &plan.env_set {
            cmd.env(k, v);
        }

        let out = cmd.output().expect("fish -c should run");
        assert!(out.status.success());
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert_eq!(stdout.trim(), "NC=ok|NONCE=UNSET");
        assert!(!stdout.contains("\x1b]133;"));
        assert!(!stdout.contains("\x1b]633;"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn test_prepare_launch_readonly_parent_dir_falls_back_safely() {
        if unsafe { libc::geteuid() } == 0 {
            return;
        }

        let parent = temp_test_dir("readonly_parent");
        fs::create_dir_all(&parent).unwrap();
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o500)).unwrap();

        let mgr = ShellIntegrationManager::with_base_dir(parent.join("shell-integration"));
        let plan = mgr.prepare_launch("/usr/bin/bash", ShellIntegrationMode::Auto);

        assert_eq!(plan.status.state, ShellIntegrationState::Fallback);
        assert!(plan.args.is_empty());
        assert!(plan.nonce.is_none());
        assert!(plan.status.reason.is_some());

        fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).unwrap();
        let _ = fs::remove_dir_all(&parent);
    }

    #[cfg(unix)]
    #[test]
    fn test_cross_shell_nested_zsh_to_bash_and_fish_preserves_parent_integration() {
        if !Path::new("/usr/bin/zsh").is_file()
            || !Path::new("/usr/bin/bash").is_file()
            || !Path::new("/usr/bin/fish").is_file()
        {
            return;
        }

        let dir = temp_test_dir("cross_shell_nested");
        let fake_home = dir.join("home");
        fs::create_dir_all(&fake_home).unwrap();
        fs::write(fake_home.join(".zshrc"), "PROMPT='Z_NEST$ '\n").unwrap();

        let mgr = ShellIntegrationManager::with_base_dir(dir.join("cfg"));
        let plan = mgr.prepare_launch("/usr/bin/zsh", ShellIntegrationMode::Auto);
        assert_eq!(plan.status.state, ShellIntegrationState::Active);
        let nonce = plan.nonce.clone().expect("zsh launch should set nonce");

        let output = spawn_shell_pty_and_run(
            "/usr/bin/zsh",
            &plan,
            &fake_home,
            &[],
            &[
                "bash --norc --noprofile -i -c 'printf \"NB_PID=%s|NB_NONCE=%s\\n\" \"${WADDLE_SHELL_INTEGRATION_PID:-none}\" \"${WADDLE_OSC_NONCE:-none}\"'",
                "fish --no-config -i -c 'printf \"NF_PID=%s|NF_NONCE=%s\\n\" (set -q WADDLE_SHELL_INTEGRATION_PID; and echo yes; or echo none) (set -q WADDLE_OSC_NONCE; and echo yes; or echo none)'",
                "printf 'AFTER_NEST_%s\\n' 'OK'",
            ],
        );

        assert!(output.contains("NB_PID=none|NB_NONCE=none"));
        assert!(output.contains("NF_PID=none|NF_NONCE=none"));
        assert!(output.contains("AFTER_NEST_OK"));

        let expected_after = format!(
            "\x1b]633;E;printf 'AFTER_NEST_%s\\\\n' 'OK';{}\x07\x1b]133;C\x07",
            nonce
        );
        assert!(
            output.contains(&expected_after),
            "parent Zsh integration should recover cleanly after cross-shell nesting; output={:?}",
            output
        );
        assert!(output.contains("\x1b]133;D;0\x07"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn test_bash_clobbered_prompt_command_keeps_shell_functional() {
        if !Path::new("/usr/bin/bash").is_file() {
            return;
        }

        let dir = temp_test_dir("bash_clobbered_pc");
        let fake_home = dir.join("home");
        fs::create_dir_all(&fake_home).unwrap();
        fs::write(fake_home.join(".bashrc"), "PS1='CLOB$ '\n").unwrap();

        let mgr = ShellIntegrationManager::with_base_dir(dir.join("cfg"));
        let plan = mgr.prepare_launch("/usr/bin/bash", ShellIntegrationMode::Auto);

        let output = spawn_shell_pty_and_run(
            "/usr/bin/bash",
            &plan,
            &fake_home,
            &[],
            &["PROMPT_COMMAND=\"\"", "printf 'ALIVE_%s\\n' 'YES'"],
        );

        assert!(output.contains("ALIVE_YES"));

        let _ = fs::remove_dir_all(&dir);
    }
}
