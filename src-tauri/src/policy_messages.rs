//! Locale-aware formatting for policy evaluation reasons (`D-P10-25` Batch 4).
//!
//! Policy evaluation, `classify_block_pattern`, `matched_pattern`, and TOCTOU checks always run on
//! canonical English strings internally so security decisions remain strictly locale-invariant.
//! Only the human-readable `reason` (and `decompose_hint` / classification display `summary`) is
//! translated at the evaluation boundary when `Locale::Ja` is requested.

use crate::messages::Locale;

pub fn localize_decompose_hint(hint: &str, locale: Locale) -> String {
    if locale == Locale::En {
        return hint.to_string();
    }
    match hint {
        "Split compound or piped commands into individual read-only simple commands to qualify for AgentSafe." => {
            "AgentSafe の対象にするには、複合コマンドやパイプを個別の読み取り専用・単純コマンドに分割してください。".to_string()
        }
        _ => hint.to_string(),
    }
}

pub fn localize_policy_reason(reason: &str, locale: Locale) -> String {
    if locale == Locale::En {
        return reason.to_string();
    }
    if let Some(ja) = translate_compound_reason(reason, locale) {
        return ja;
    }
    if let Some(ja) = translate_exact_reason(reason) {
        return ja.to_string();
    }
    if let Some(ja) = translate_parameterized_reason(reason) {
        return ja;
    }
    reason.to_string()
}

fn translate_compound_reason(reason: &str, locale: Locale) -> Option<String> {
    if let Some(rest) = reason.strip_prefix("Pipeline segment #") {
        if let Some((num, inner)) = rest.split_once(" is blocked: ") {
            return Some(format!(
                "パイプラインセグメント #{} がブロックされました: {}",
                num,
                localize_policy_reason(inner, locale)
            ));
        }
        if let Some((num, tail)) = rest.split_once(" must not be empty") {
            if tail.is_empty() {
                return Some(format!("パイプラインセグメント #{} は空にできません", num));
            }
        }
    }
    if let Some(rest) = reason.strip_prefix("Pipeline requires approval (") {
        if let Some(details) = rest.strip_suffix(')') {
            let localized = details
                .split("; ")
                .map(|part| localize_policy_reason(part, locale))
                .collect::<Vec<_>>()
                .join("; ");
            return Some(format!("パイプラインの承認が必要です ({})", localized));
        }
    }
    if let Some(rest) = reason.strip_prefix("segment #") {
        if let Some((num, inner)) = rest.split_once(": ") {
            return Some(format!(
                "セグメント #{}: {}",
                num,
                localize_policy_reason(inner, locale)
            ));
        }
    }
    if let Some((lhs, rhs)) = reason.split_once(" / ") {
        let l_ja = localize_policy_reason(lhs, locale);
        let r_ja = localize_policy_reason(rhs, locale);
        if l_ja != lhs || r_ja != rhs {
            return Some(format!("{} / {}", l_ja, r_ja));
        }
    }
    None
}

fn translate_exact_reason(reason: &str) -> Option<&'static str> {
    Some(match reason {
        // command_policy.rs: CommandPolicy::evaluate
        "Empty input" => "入力が空です",
        "Environment variable dump exposes secrets/credentials in plaintext" => {
            "環境変数のダンプは機密情報・認証情報を平文で露出します"
        }
        "Pure non-destructive display or search operation permitted" => {
            "非破壊的な表示・検索操作のため許可されました"
        }
        "Irrevocable destructive operation: Shell fork bomb detected" => {
            "取り返しのつかない破壊的操作: シェルフォークボムを検出しました"
        }
        "Irrevocable destructive operation: Direct disk block device overwrite via dd" => {
            "取り返しのつかない破壊的操作: dd によるディスクブロックデバイスの直接上書きです"
        }
        "Irrevocable destructive operation: Overwriting block device via dd" => {
            "取り返しのつかない破壊的操作: dd によるブロックデバイスの上書きです"
        }
        "Irrevocable destructive operation: Python shutil.rmtree targeting root" => {
            "取り返しのつかない破壊的操作: Python shutil.rmtree によるルート削除です"
        }
        "Irrevocable destructive operation: Irreversible git repository clean (untracked & ignored files)" => {
            "取り返しのつかない破壊的操作: 復元不能な git clean（未追跡・無視ファイル削除）です"
        }
        "Shell internal field separator ($IFS) obfuscation pattern detected" => {
            "シェルの $IFS 難読化パターンを検出しました"
        }
        "Arbitrary command execution via xargs" => "xargs による任意コマンド実行です",
        "Indirect command execution via env" => "env による間接コマンド実行です",
        "Recursive filesystem item processing/execution via find" => {
            "find による再帰的なファイル処理・コマンド実行です"
        }
        "Dynamic command evaluation via eval" => "eval による動的コマンド評価です",
        "Subshell command substitution via '$(' detected" => {
            "サブシェルコマンド置換 '$(' を検出しました"
        }
        "Backtick subshell command substitution detected" => {
            "バッククォートによるサブシェルコマンド置換を検出しました"
        }
        "Base64 decode pipeline detected (potential obfuscation)" => {
            "Base64 デコードパイプラインを検出しました（難読化の可能性）"
        }
        "Remote script download and execution pattern (curl/wget | ...)" => {
            "リモートスクリプトのダウンロード・実行パターン (curl/wget | ...) です"
        }
        "Git remote history overwrite or branch deletion via push" => {
            "push によるリモート Git 履歴の上書きまたはブランチ削除です"
        }
        "Git branch deletion via branch -d/-D" => "branch -d/-D による Git ブランチ削除です",
        "Non-destructive or read-only operation permitted" => {
            "非破壊的または読み取り専用操作のため許可されました"
        }

        // command_policy.rs: evaluate_execution_policy_with_stdin / syntax / segment / grammar
        "Control characters, newlines, or tabs are forbidden in Agent commands" => {
            "Agent コマンドに制御文字・改行・タブは使用できません"
        }
        "Agent command exceeds maximum allowed length" => {
            "Agent コマンドが最大許容長を超えています"
        }
        "Empty command" => "コマンドが空です",
        "Shell metacharacters or compound operators require decomposition or approval" => {
            "シェルメタ文字または複合演算子を含むため、分割または承認が必要です"
        }
        "Quoted executable token is excluded from AgentSafe (D-P0-06)" => {
            "引用された実行ファイルトークンは AgentSafe の対象外です (D-P0-06)"
        }
        "Workspace anchor changed between evaluation and re-verification (TOCTOU)" => {
            "評価時と再検証時の間でワークスペースアンカーが変化しました (TOCTOU)"
        }
        "CWD anchor changed between evaluation and re-verification (TOCTOU)" => {
            "評価時と再検証時の間で CWD アンカーが変化しました (TOCTOU)"
        }
        "Verified path records cannot be re-verified without an anchored workspace" => {
            "固定されたワークスペースがないため検証済みパス記録を再検証できません"
        }
        "Command substitution '$(' is forbidden in Agent commands" => {
            "Agent コマンドではコマンド置換 '$(' は禁止されています"
        }
        "Backtick command substitution is forbidden in Agent commands" => {
            "Agent コマンドではバッククォートコマンド置換は禁止されています"
        }
        "Process substitution '<(' is forbidden in Agent commands" => {
            "Agent コマンドではプロセス置換 '<(' は禁止されています"
        }
        "Process substitution '>(' is forbidden in Agent commands" => {
            "Agent コマンドではプロセス置換 '>(' は禁止されています"
        }
        "Subshell or Fish command substitution '(...)' is forbidden in Agent commands" => {
            "Agent コマンドではサブシェルまたは Fish コマンド置換 '(...)' は禁止されています"
        }
        "Here-document redirection '<<' is forbidden in Agent commands" => {
            "Agent コマンドではヒアドキュメントリダイレクト '<<' は禁止されています"
        }
        "Output redirection '>' is forbidden under AgentBlock (D-B4)" => {
            "出力リダイレクト '>' は AgentBlock で禁止されています (D-B4)"
        }
        "Output redirection '&>' is forbidden under AgentBlock (D-B4)" => {
            "出力リダイレクト '&>' は AgentBlock で禁止されています (D-B4)"
        }
        "Empty file destination cannot be relaxed under D-B4" => {
            "空のファイル宛先は D-B4 で緩和できません"
        }
        "Read-write redirection '<>' is forbidden under AgentBlock (D-B4)" => {
            "読み書きリダイレクト '<>' は AgentBlock で禁止されています (D-B4)"
        }
        "Output redirection '&>>' is forbidden under AgentBlock (D-B4)" => {
            "出力リダイレクト '&>>' は AgentBlock で禁止されています (D-B4)"
        }
        "Clobber redirection '>|' is forbidden under AgentBlock (D-B4)" => {
            "上書きリダイレクト '>|' は AgentBlock で禁止されています (D-B4)"
        }
        "File descriptor duplication redirection is forbidden under AgentBlock (D-B4)" => {
            "ファイル記述子複製リダイレクトは AgentBlock で禁止されています (D-B4)"
        }
        "Trailing escape in redirection target (fail-closed)" => {
            "リダイレクト宛先の末尾に不正なエスケープがあります (fail-closed)"
        }
        "Piped remote script execution or obfuscated decode pipeline is forbidden" => {
            "パイプ経由のリモートスクリプト実行または難読化デコードパイプラインは禁止されています"
        }
        "Piped remote script execution or shell pipeline target is forbidden" => {
            "パイプ経由のリモートスクリプト実行またはシェルパイプライン宛先は禁止されています"
        }
        "Only plain single-target 'touch <path>' is eligible for relaxation (D-B4)" => {
            "緩和対象は単一宛先の単純な 'touch <path>' のみです (D-B4)"
        }
        "Only plain two-operand 'cp <src> <dst>' (no recursive/option flags) is eligible for relaxation (D-B4)" => {
            "緩和対象は再帰・オプション無しの 'cp <src> <dst>' のみです (D-B4)"
        }
        "Only single-target 'mkdir <path>' or 'mkdir -p <path>' is eligible for relaxation (D-B4)" => {
            "緩和対象は単一宛先の 'mkdir <path>' または 'mkdir -p <path>' のみです (D-B4)"
        }
        "File creation/modification/deletion via 'tee' is forbidden in v1 (D-B4)" => {
            "'tee' によるファイル作成・変更・削除は v1 で禁止されています (D-B4)"
        }
        "File creation/modification/deletion via 'tee' without destination operand is blocked (D-B4)" => {
            "宛先オペランドのない 'tee' によるファイル作成・変更・削除はブロックされます (D-B4)"
        }
        "Interactive privilege escalation via sudo is forbidden in Agent execution" => {
            "Agent 実行では sudo による対話的な権限昇格は禁止されています"
        }
        "Recursive mass deletion via 'rm -r/-rf' is permanently blocked (D-B4)" => {
            "'rm -r/-rf' による再帰的な大量削除は恒久的にブロックされます (D-B4)"
        }
        "File deletion via 'rm' is forbidden in v1 (D-B4)" => {
            "'rm' によるファイル削除は v1 で禁止されています (D-B4)"
        }
        "File write via 'sort -o/--output' is forbidden in v1 (D-B4)" => {
            "'sort -o/--output' によるファイル書き込みは v1 で禁止されています (D-B4)"
        }
        "In-place file editing via 'sed -i' is forbidden in v1 (D-B4)" => {
            "'sed -i' によるインプレース編集は v1 で禁止されています (D-B4)"
        }
        "Destructive 'git reset --hard' is permanently blocked (D-B4)" => {
            "破壊的な 'git reset --hard' は恒久的にブロックされます (D-B4)"
        }
        "Destructive 'git clean -f' is permanently blocked (D-B4)" => {
            "破壊的な 'git clean -f' は恒久的にブロックされます (D-B4)"
        }
        "Working-tree overwrite via 'git restore' is permanently blocked (D-B4)" => {
            "'git restore' による作業ツリー上書きは恒久的にブロックされます (D-B4)"
        }
        "Working-tree overwrite via 'git checkout' is permanently blocked (D-B4)" => {
            "'git checkout' による作業ツリー上書きは恒久的にブロックされます (D-B4)"
        }
        "Working-tree patch application via 'git apply' is forbidden in v1 (D-B4)" => {
            "'git apply' による作業ツリーへのパッチ適用は v1 で禁止されています (D-B4)"
        }
        "Single-quoted argument contains backslash or control character forbidden by D-P0-06" => {
            "シングルクォート引数に D-P0-06 で禁止されたバックスラッシュまたは制御文字が含まれています"
        }
        "Unclosed single quote" => "シングルクォートが閉じられていません",
        "Adjacent quote or unquoted suffix concatenation is forbidden by D-P0-06" => {
            "隣接クォートまたは非引用接尾辞の連結は D-P0-06 で禁止されています"
        }
        "Double-quoted argument contains '\\', '$', '`', '!', or control character forbidden by D-P0-06" => {
            "ダブルクォート引数に D-P0-06 で禁止された '\\'・'$'・'`'・'!' または制御文字が含まれています"
        }
        "Unclosed double quote" => "ダブルクォートが閉じられていません",
        "Empty token or trailing '=' outside D-P0-06 grammar" => {
            "空トークンまたは末尾の '=' は D-P0-06 文法外です"
        }

        // command_policy.rs: pipeline errors
        "Pipeline must contain at least one segment" => {
            "パイプラインには少なくとも 1 つのセグメントが必要です"
        }
        "command substitution '$(' is forbidden" => "コマンド置換 '$(' は禁止されています",
        "backtick command substitution is forbidden" => {
            "バッククォートコマンド置換は禁止されています"
        }
        "nested pipe '|' is not allowed inside a segment" => {
            "セグメント内にネストされたパイプ '|' は許可されていません"
        }
        "logical AND operator '&&' is not allowed" => "論理 AND 演算子 '&&' は許可されていません",
        "redirection '&>' is not allowed" => "リダイレクト '&>' は許可されていません",
        "background operator '&' is not allowed" => "バックグラウンド演算子 '&' は許可されていません",
        "command separator ';' is not allowed" => "コマンド区切り ';' は許可されていません",
        "process substitution '>(' is not allowed" => "プロセス置換 '>(' は許可されていません",
        "output redirection '>' is not allowed" => "出力リダイレクト '>' は許可されていません",
        "process substitution '<(' is not allowed" => "プロセス置換 '<(' は許可されていません",
        "heredoc redirection '<<' is not allowed" => {
            "ヒアドキュメントリダイレクト '<<' は許可されていません"
        }
        "input redirection '<' is not allowed" => "入力リダイレクト '<' は許可されていません",
        "subshell/command substitution '(...)' is not allowed" => {
            "サブシェル・コマンド置換 '(...)' は許可されていません"
        }
        "unclosed quote at segment boundary" => "セグメント境界でクォートが閉じられていません",

        // normalization.rs exact messages
        "Empty or control-character executable token" => {
            "実行ファイルトークンが空または制御文字を含んでいます"
        }
        "Workspace root contains control characters or NUL" => {
            "ワークスペースルートに制御文字または NUL が含まれています"
        }
        "CWD contains control characters or NUL" => "CWD に制御文字または NUL が含まれています",
        "Empty CWD cannot be verified inside workspace" => {
            "空の CWD はワークスペース内で検証できません"
        }
        "Control character or NUL in path argument" => {
            "パス引数に制御文字または NUL が含まれています"
        }
        "Workspace root entity changed during path traversal (TOCTOU)" => {
            "パス走査中にワークスペースルートの実体が変化しました (TOCTOU)"
        }
        "Pinned CWD cannot be verified without an anchored workspace" => {
            "固定されたワークスペースがないため固定 CWD を検証できません"
        }
        "Workspace and CWD boundaries verified under D-P0-08" => {
            "D-P0-08 のもとでワークスペースおよび CWD 境界を検証済み"
        }
        "Workspace anchor changed between verification steps (TOCTOU)" => {
            "検証ステップ間でワークスペースアンカーが変化しました (TOCTOU)"
        }

        // argv_schema.rs exact messages
        "Unsupported argument for read-only 'pwd'" => {
            "読み取り専用 'pwd' ではサポートされない引数です"
        }
        "Symlink-following flag '--dereference' on 'file' requires approval (D-P0-08)" => {
            "'file' のシンボリックリンク追跡フラグ '--dereference' は承認が必要です (D-P0-08)"
        }
        "Symlink-following recursive grep '-R' requires approval (D-P0-08)" => {
            "シンボリックリンク追跡の再帰 grep '-R' は承認が必要です (D-P0-08)"
        }
        "Missing git subcommand" => "git のサブコマンドが指定されていません",

        _ => return None,
    })
}

fn match_between<'a>(s: &'a str, prefix: &str, suffix: &str) -> Option<&'a str> {
    s.strip_prefix(prefix)?.strip_suffix(suffix)
}

fn match_two<'a>(s: &'a str, prefix: &str, mid: &str, suffix: &str) -> Option<(&'a str, &'a str)> {
    let rest = s.strip_prefix(prefix)?.strip_suffix(suffix)?;
    rest.split_once(mid)
}

fn match_three<'a>(
    s: &'a str,
    prefix: &str,
    mid1: &str,
    mid2: &str,
    suffix: &str,
) -> Option<(&'a str, &'a str, &'a str)> {
    let rest = s.strip_prefix(prefix)?.strip_suffix(suffix)?;
    let (a, rem) = rest.split_once(mid1)?;
    let (b, c) = rem.split_once(mid2)?;
    Some((a, b, c))
}

fn translate_parameterized_reason(s: &str) -> Option<String> {
    // --- command_policy.rs: CommandPolicy::evaluate ---
    if let Some(target) = match_between(
        s,
        "Sensitive credential/key file access attempt detected: '",
        "'",
    ) {
        return Some(format!(
            "機密資格情報・鍵ファイルへのアクセス試行を検出しました: '{}'",
            target
        ));
    }
    if let Some(tool) = match_between(
        s,
        "Irrevocable destructive operation: Disk manipulation utility '",
        "' blocked",
    ) {
        return Some(format!(
            "取り返しのつかない破壊的操作: ディスク操作ユーティリティ '{}' はブロックされました",
            tool
        ));
    }
    if let Some(target) = match_between(
        s,
        "Irrevocable destructive operation: Catastrophic root/system recursive deletion targeting '",
        "'",
    ) {
        return Some(format!(
            "取り返しのつかない破壊的操作: ルート・システム領域 '{}' の再帰的削除です",
            target
        ));
    }
    if let Some(redir) = match_between(
        s,
        "Irrevocable destructive operation: Direct redirection to system directory/device '",
        "'",
    ) {
        return Some(format!(
            "取り返しのつかない破壊的操作: システムディレクトリ・デバイス '{}' への直接リダイレクトです",
            redir
        ));
    }
    if let Some(kw) = match_between(s, "Privilege elevation required via '", "'") {
        return Some(format!("'{}' による権限昇格が必要です", kw));
    }
    if let Some(matched) = match_between(s, "Indirect shell script execution via '", "'") {
        return Some(format!("'{}' による間接シェルスクリプト実行です", matched));
    }
    if let Some(ip) = match_between(s, "Dynamic inline code evaluation via interpreter '", "'") {
        return Some(format!(
            "インタプリタ '{}' による動的インラインコード評価です",
            ip
        ));
    }
    if let Some(pm) = match_between(
        s,
        "Environment package installation or modification via '",
        "'",
    ) {
        return Some(format!(
            "'{}' によるパッケージのインストールまたは環境変更です",
            pm
        ));
    }
    if let Some(pipe) = match_between(
        s,
        "Unverified remote code execution or process substitution via '",
        "'",
    ) {
        return Some(format!(
            "'{}' による未検証リモートコード実行またはプロセス置換です",
            pipe
        ));
    }
    if let Some(perm) = match_between(
        s,
        "System permission, ownership, or firewall rule alteration via '",
        "'",
    ) {
        return Some(format!(
            "'{}' によるシステム権限・所有者・ファイアウォール設定の変更です",
            perm
        ));
    }
    if let Some(del) = match_between(s, "File deletion or git history reset via '", "'") {
        return Some(format!(
            "'{}' によるファイル削除または Git 履歴リセットです",
            del
        ));
    }
    if let Some(pc) = match_between(s, "System state change or power termination via '", "'") {
        return Some(format!("'{}' によるシステム状態変更または電源操作です", pc));
    }

    // --- command_policy.rs: AgentSafe / D-B4 / D-P10-16..18 / segments ---
    if let Some((cmd, path)) = match_two(
        s,
        "Verified read-only simple command '",
        "' -> '",
        "' within AgentSafe grammar",
    ) {
        return Some(format!(
            "AgentSafe 文法内の検証済み読み取り専用・単純コマンド '{}' -> '{}'",
            cmd, path
        ));
    }
    if let Some(dst) = match_between(
        s,
        "Dynamic/unresolvable file destination '",
        "' cannot be relaxed under D-B4",
    ) {
        return Some(format!(
            "動的または解決不能なファイル宛先 '{}' は D-B4 で緩和できません",
            dst
        ));
    }
    if let Some(dst) = match_between(
        s,
        "Home directory is unavailable to expand '",
        "' (fail-closed, D-P10-17)",
    ) {
        return Some(format!(
            "'{}' を展開するホームディレクトリが取得できません (fail-closed, D-P10-17)",
            dst
        ));
    }
    if let Some(dst) = match_between(
        s,
        "Unsupported tilde destination '",
        "' (only '~/' is eligible under D-P10-17)",
    ) {
        return Some(format!(
            "非対応のチルダ宛先 '{}' です（D-P10-17 の対象は '~/' のみ）",
            dst
        ));
    }
    if let Some(dst) = match_between(
        s,
        "Quoted tilde destination '",
        "' is not expanded and cannot be relaxed (D-P10-17)",
    ) {
        return Some(format!(
            "引用されたチルダ宛先 '{}' は展開されないため緩和できません (D-P10-17)",
            dst
        ));
    }
    if let Some((dst, vfs)) = match_two(
        s,
        "Destination '",
        "' resolves under virtual filesystem '",
        "' (AgentBlock, D-P0-08)",
    ) {
        return Some(format!(
            "宛先 '{}' は仮想ファイルシステム '{}' 配下に解決されます (AgentBlock, D-P0-08)",
            dst, vfs
        ));
    }
    if let Some((dst, path, kind)) = match_three(
        s,
        "Destination '",
        "' resolves under sensitive credential path '",
        "' (",
        ") (AgentBlock, D-P0-08)",
    ) {
        return Some(format!(
            "宛先 '{}' は機密資格情報パス '{}' ({}) 配下に解決されます (AgentBlock, D-P0-08)",
            dst, path, kind
        ));
    }
    if let Some(dst) = match_between(
        s,
        "Destination '",
        "' traverses an unresolvable symlink parent (D-P0-08)",
    ) {
        return Some(format!(
            "宛先 '{}' は解決不能なシンボリックリンク親ディレクトリを経由しています (D-P0-08)",
            dst
        ));
    }
    if let Some(dst) = match_between(
        s,
        "Same-run destination '",
        "' is no longer a regular non-symlink file; blocked (D-P10-18)",
    ) {
        return Some(format!(
            "同一 run の宛先 '{}' が非シンボリックリンクの通常ファイルではなくなったためブロックされました (D-P10-18)",
            dst
        ));
    }
    if let Some(dst) = match_between(
        s,
        "Destination '",
        "' already exists (including symlink); only new creation is allowed (D-B4)",
    ) {
        return Some(format!(
            "宛先 '{}' は既に存在します（シンボリックリンク含む）。新規作成のみ許可されています (D-B4)",
            dst
        ));
    }
    if let Some((dst, sym)) = match_two(
        s,
        "mkdir -p destination '",
        "' traverses symlink '",
        "'; blocked (D-P0-08/D-B4)",
    ) {
        return Some(format!(
            "mkdir -p の宛先 '{}' はシンボリックリンク '{}' を経由するためブロックされました (D-P0-08/D-B4)",
            dst, sym
        ));
    }
    if let Some(anc) = match_between(
        s,
        "mkdir -p ancestor '",
        "' is not a directory; blocked (D-B4)",
    ) {
        return Some(format!(
            "mkdir -p の親パス '{}' がディレクトリではないためブロックされました (D-B4)",
            anc
        ));
    }
    if let Some(anc) = match_between(
        s,
        "mkdir -p ancestor '",
        "' could not be inspected; blocked (fail-closed)",
    ) {
        return Some(format!(
            "mkdir -p の親パス '{}' を検査できないためブロックされました (fail-closed)",
            anc
        ));
    }
    if let Some(dst) = match_between(s, "Destination '", "' could not be inspected (fail-closed)") {
        return Some(format!(
            "宛先 '{}' を検査できませんでした (fail-closed)",
            dst
        ));
    }
    if let Some(op) = match_between(
        s,
        "Output redirection '",
        "' target could not be parsed statically (D-B4)",
    ) {
        return Some(format!(
            "出力リダイレクト '{}' の宛先を静的に解析できませんでした (D-B4)",
            op
        ));
    }
    if let Some(cmd) = match_between(
        s,
        "Piped stdin code execution via '",
        "' is forbidden in Agent execution",
    ) {
        return Some(format!(
            "Agent 実行では '{}' へのパイプ stdin コード実行は禁止されています",
            cmd
        ));
    }
    if let Some(opt) = match_between(
        s,
        "Unsupported tee option '",
        "'; only '-a'/'--append' is eligible for relaxation (D-P10-16)",
    ) {
        return Some(format!(
            "非対応の tee オプション '{}' です（緩和対象は '-a'/'--append' のみ, D-P10-16）",
            opt
        ));
    }
    if let Some(dst) = match_between(
        s,
        "tee destination '",
        "' is a symlink and cannot be relaxed (D-P0-08/D-P10-16)",
    ) {
        return Some(format!(
            "tee の宛先 '{}' はシンボリックリンクのため緩和できません (D-P0-08/D-P10-16)",
            dst
        ));
    }
    if let Some(dst) = match_between(
        s,
        "tee destination '",
        "' is not a regular file and cannot be relaxed (D-P10-16)",
    ) {
        return Some(format!(
            "tee の宛先 '{}' は通常ファイルではないため緩和できません (D-P10-16)",
            dst
        ));
    }
    if let Some(dst) = match_between(
        s,
        "tee destination '",
        "' could not be inspected (fail-closed)",
    ) {
        return Some(format!(
            "tee の宛先 '{}' を検査できませんでした (fail-closed)",
            dst
        ));
    }
    if let Some(cmd) = match_between(
        s,
        "Interactive or TTY-blocking command '",
        "' is forbidden in Agent execution",
    ) {
        return Some(format!(
            "Agent 実行では対話型または TTY 待機コマンド '{}' は禁止されています",
            cmd
        ));
    }
    if let Some(cmd) = match_between(
        s,
        "Interactive REPL invocation '",
        "' is forbidden in Agent execution",
    ) {
        return Some(format!(
            "Agent 実行では対話型 REPL '{}' の起動は禁止されています",
            cmd
        ));
    }
    if let Some(cmd) = match_between(
        s,
        "File creation/modification/deletion via '",
        "' is forbidden in v1 (D-B4)",
    ) {
        return Some(format!(
            "'{}' によるファイル作成・変更・削除は v1 で禁止されています (D-B4)",
            cmd
        ));
    }
    if let Some(cmd) = match_between(
        s,
        "In-place file editing via '",
        " -i inplace' is forbidden in v1 (D-B4)",
    ) {
        return Some(format!(
            "'{} -i inplace' によるインプレース編集は v1 で禁止されています (D-B4)",
            cmd
        ));
    }
    if let Some(cmd) = match_between(
        s,
        "In-place file editing via '",
        " -i' is forbidden in v1 (D-B4)",
    ) {
        return Some(format!(
            "'{} -i' によるインプレース編集は v1 で禁止されています (D-B4)",
            cmd
        ));
    }
    if let Some(flag) = match_between(
        s,
        "Mutating or command-executing find flag '",
        "' is forbidden in Agent execution",
    ) {
        return Some(format!(
            "Agent 実行では変更またはコマンド実行を伴う find フラグ '{}' は禁止されています",
            flag
        ));
    }
    if let Some(sub) = match_between(
        s,
        "Working-tree file modification via 'git ",
        "' is forbidden in v1 (D-B4)",
    ) {
        return Some(format!(
            "'git {}' による作業ツリー変更は v1 で禁止されています (D-B4)",
            sub
        ));
    }
    if let Some(ch) = match_between(
        s,
        "Character '",
        "' is outside UnquotedSafeToken grammar (D-P0-06)",
    ) {
        return Some(format!(
            "文字 '{}' は UnquotedSafeToken 文法外です (D-P0-06)",
            ch
        ));
    }

    // --- normalization.rs: ExecutableError ---
    if let Some(cmd) = match_between(
        s,
        "Command '",
        "' is outside the AgentSafe read-only allowlist (D-A2)",
    ) {
        return Some(format!(
            "コマンド '{}' は AgentSafe の読み取り専用許可リスト外です (D-A2)",
            cmd
        ));
    }
    if let Some(cmd) = match_between(
        s,
        "Shell builtin '",
        "' is excluded from AgentSafe execution (D-P0-06)",
    ) {
        return Some(format!(
            "シェル組み込みコマンド '{}' は AgentSafe 実行の対象外です (D-P0-06)",
            cmd
        ));
    }
    if let Some(cmd) = match_between(
        s,
        "Executable '",
        "' must be pre-resolved to a trusted system absolute path",
    ) {
        return Some(format!(
            "実行ファイル '{}' は信頼できるシステムの絶対パスへ事前解決されている必要があります",
            cmd
        ));
    }
    if let Some((cmd, path)) = match_two(
        s,
        "PATH hijacking detected: '",
        "' resolves to untrusted path '",
        "'",
    ) {
        return Some(format!(
            "PATH ハイジャックを検出しました: '{}' が信頼できないパス '{}' に解決されました",
            cmd, path
        ));
    }
    if let Some(cmd) = match_between(
        s,
        "Command '",
        "' could not be resolved to a trusted system binary on PATH",
    ) {
        return Some(format!(
            "コマンド '{}' を PATH 上の信頼できるシステムバイナリへ解決できませんでした",
            cmd
        ));
    }

    // --- normalization.rs: Workspace / CWD / Path / Symlink ---
    if let Some(p) = match_between(
        s,
        "Virtual filesystem workspace '",
        "' is forbidden (D-P0-08)",
    ) {
        return Some(format!(
            "仮想ファイルシステムのワークスペース '{}' は禁止されています (D-P0-08)",
            p
        ));
    }
    if let Some((p, k)) = match_two(
        s,
        "Sensitive credential workspace '",
        "' (",
        ") is forbidden (D-P0-08)",
    ) {
        return Some(format!(
            "機密資格情報のワークスペース '{}' ({}) は禁止されています (D-P0-08)",
            p, k
        ));
    }
    if let Some(p) = match_between(
        s,
        "Workspace root resolves to virtual filesystem '",
        "' (D-P0-08)",
    ) {
        return Some(format!(
            "ワークスペースルートが仮想ファイルシステム '{}' に解決されます (D-P0-08)",
            p
        ));
    }
    if let Some((p, k)) = match_two(
        s,
        "Workspace root resolves to sensitive credential store '",
        "' (",
        ")",
    ) {
        return Some(format!(
            "ワークスペースルートが機密資格情報ストア '{}' ({}) に解決されます",
            p, k
        ));
    }
    if let Some(p) = match_between(
        s,
        "Workspace ancestor '",
        "' is world-writable without sticky bit (D-P0-08)",
    ) {
        return Some(format!(
            "ワークスペースの親ディレクトリ '{}' が sticky bit なしで全員書き込み可能です (D-P0-08)",
            p
        ));
    }
    if let Some(p) = match_between(
        s,
        "Workspace root '",
        "' is world-writable without sticky bit (D-P0-08)",
    ) {
        return Some(format!(
            "ワークスペースルート '{}' が sticky bit なしで全員書き込み可能です (D-P0-08)",
            p
        ));
    }
    if let Some(p) = match_between(
        s,
        "Workspace root '",
        "' became world-writable without sticky bit",
    ) {
        return Some(format!(
            "ワークスペースルート '{}' が sticky bit なしで全員書き込み可能になりました",
            p
        ));
    }
    if let Some(p) = match_between(
        s,
        "Workspace root '",
        "' was replaced with a symlink (TOCTOU detected)",
    ) {
        return Some(format!(
            "ワークスペースルート '{}' がシンボリックリンクに置換されました (TOCTOU 検出)",
            p
        ));
    }
    if let Some(p) = match_between(s, "Workspace root '", "' was replaced with a symlink") {
        return Some(format!(
            "ワークスペースルート '{}' がシンボリックリンクに置換されました",
            p
        ));
    }
    if let Some((p, e)) = match_two(s, "Workspace root '", "' does not exist: ", "") {
        return Some(format!(
            "ワークスペースルート '{}' が存在しません: {}",
            p, e
        ));
    }
    if let Some((p, e)) = match_two(s, "Failed to canonicalize workspace root '", "': ", "") {
        return Some(format!(
            "ワークスペースルート '{}' の正規化に失敗しました: {}",
            p, e
        ));
    }
    if let Some(p) = match_between(
        s,
        "Parent directory traversal '..' in CWD '",
        "' requires approval",
    ) {
        return Some(format!(
            "CWD '{}' に親ディレクトリ参照 '..' を含むため承認が必要です",
            p
        ));
    }
    if let Some(p) = match_between(
        s,
        "Parent directory traversal '..' in '",
        "' requires approval",
    ) {
        return Some(format!(
            "'{}' に親ディレクトリ参照 '..' を含むため承認が必要です",
            p
        ));
    }
    if let Some(p) = match_between(
        s,
        "Virtual filesystem target '",
        "' is forbidden under AgentBlock (D-P0-08)",
    ) {
        return Some(format!(
            "仮想ファイルシステム宛先 '{}' は AgentBlock で禁止されています (D-P0-08)",
            p
        ));
    }
    if let Some((p, k)) = match_two(
        s,
        "Sensitive credential target '",
        "' (",
        ") is forbidden under AgentBlock (D-P0-08)",
    ) {
        return Some(format!(
            "機密資格情報宛先 '{}' ({}) は AgentBlock で禁止されています (D-P0-08)",
            p, k
        ));
    }
    if let Some(p) = match_between(
        s,
        "Virtual filesystem CWD '",
        "' is forbidden under AgentBlock (D-P0-08)",
    ) {
        return Some(format!(
            "仮想ファイルシステムの CWD '{}' は AgentBlock で禁止されています (D-P0-08)",
            p
        ));
    }
    if let Some((p, k)) = match_two(
        s,
        "Sensitive credential CWD '",
        "' (",
        ") is forbidden under AgentBlock (D-P0-08)",
    ) {
        return Some(format!(
            "機密資格情報の CWD '{}' ({}) は AgentBlock で禁止されています (D-P0-08)",
            p, k
        ));
    }
    if let Some((raw, canon)) = match_two(
        s,
        "CWD '",
        "' resolves to virtual filesystem '",
        "' (AgentBlock, D-P0-08)",
    ) {
        return Some(format!(
            "CWD '{}' が仮想ファイルシステム '{}' に解決されます (AgentBlock, D-P0-08)",
            raw, canon
        ));
    }
    if let Some((raw, canon, k)) = match_three(
        s,
        "CWD '",
        "' resolves to sensitive credential '",
        "' (",
        ") (AgentBlock, D-P0-08)",
    ) {
        return Some(format!(
            "CWD '{}' が機密資格情報 '{}' ({}) に解決されます (AgentBlock, D-P0-08)",
            raw, canon, k
        ));
    }
    if let Some(p) = match_between(
        s,
        "CWD '",
        "' without an anchored workspace_root requires approval",
    ) {
        return Some(format!(
            "固定された workspace_root がないため CWD '{}' には承認が必要です",
            p
        ));
    }
    if let Some((cwd, ws)) = match_two(s, "CWD '", "' is outside workspace root '", "'") {
        return Some(format!(
            "CWD '{}' がワークスペースルート '{}' の外にあります",
            cwd, ws
        ));
    }
    if let Some((cwd, ws)) = match_two(s, "CWD '", "' is outside anchored workspace '", "'") {
        return Some(format!(
            "CWD '{}' が固定ワークスペース '{}' の外にあります",
            cwd, ws
        ));
    }
    if let Some(p) = match_between(
        s,
        "Absolute path '",
        "' without bound workspace requires approval",
    ) {
        return Some(format!(
            "紐付けワークスペースがないため絶対パス '{}' には承認が必要です",
            p
        ));
    }
    if let Some(p) = match_between(s, "Path '", "' is outside workspace root") {
        return Some(format!("パス '{}' はワークスペースルートの外にあります", p));
    }
    if let Some((p, ws)) = match_two(
        s,
        "Path '",
        "' no longer falls under anchored workspace '",
        "'",
    ) {
        return Some(format!(
            "パス '{}' は固定ワークスペース '{}' 配下にありません",
            p, ws
        ));
    }
    if let Some(p) = match_between(
        s,
        "Symlink component in path '",
        "' requires approval (D-P0-08)",
    ) {
        return Some(format!(
            "パス '{}' にシンボリックリンクが含まれるため承認が必要です (D-P0-08)",
            p
        ));
    }
    if let Some(p) = match_between(
        s,
        "Symlink component in CWD '",
        "' requires approval (D-P0-08)",
    ) {
        return Some(format!(
            "CWD '{}' にシンボリックリンクが含まれるため承認が必要です (D-P0-08)",
            p
        ));
    }
    if let Some(p) = match_between(
        s,
        "Device file '",
        "' is forbidden under AgentBlock (D-P0-08)",
    ) {
        return Some(format!(
            "デバイスファイル '{}' は AgentBlock で禁止されています (D-P0-08)",
            p
        ));
    }
    if let Some(p) = match_between(s, "FIFO/socket '", "' requires approval (D-P0-08)") {
        return Some(format!(
            "FIFO/ソケット '{}' には承認が必要です (D-P0-08)",
            p
        ));
    }
    if let Some(p) = match_between(
        s,
        "Directory '",
        "' is world-writable without sticky bit (D-P0-08)",
    ) {
        return Some(format!(
            "ディレクトリ '{}' が sticky bit なしで全員書き込み可能です (D-P0-08)",
            p
        ));
    }
    if let Some(p) = match_between(
        s,
        "CWD directory '",
        "' is world-writable without sticky bit (D-P0-08)",
    ) {
        return Some(format!(
            "CWD ディレクトリ '{}' が sticky bit なしで全員書き込み可能です (D-P0-08)",
            p
        ));
    }
    if let Some((sym, target)) = match_two(
        s,
        "Symlink '",
        "' points to virtual filesystem '",
        "' (AgentBlock, D-P0-08)",
    ) {
        return Some(format!(
            "シンボリックリンク '{}' が仮想ファイルシステム '{}' を指しています (AgentBlock, D-P0-08)",
            sym, target
        ));
    }
    if let Some((sym, target)) = match_two(
        s,
        "Symlink '",
        "' resolves to virtual filesystem '",
        "' (AgentBlock, D-P0-08)",
    ) {
        return Some(format!(
            "シンボリックリンク '{}' が仮想ファイルシステム '{}' に解決されます (AgentBlock, D-P0-08)",
            sym, target
        ));
    }
    if let Some((sym, target, kind)) = match_three(
        s,
        "Symlink '",
        "' points to sensitive credential '",
        "' (",
        ") (AgentBlock, D-P0-08)",
    ) {
        return Some(format!(
            "シンボリックリンク '{}' が機密資格情報 '{}' ({}) を指しています (AgentBlock, D-P0-08)",
            sym, target, kind
        ));
    }
    if let Some((sym, target, kind)) = match_three(
        s,
        "Symlink '",
        "' resolves to sensitive credential '",
        "' (",
        ") (AgentBlock, D-P0-08)",
    ) {
        return Some(format!(
            "シンボリックリンク '{}' が機密資格情報 '{}' ({}) に解決されます (AgentBlock, D-P0-08)",
            sym, target, kind
        ));
    }
    if let Some(p) = match_between(
        s,
        "Path '",
        "' target entity changed after verification (TOCTOU detected)",
    ) {
        return Some(format!(
            "パス '{}' の対象実体が検証後に変化しました (TOCTOU 検出)",
            p
        ));
    }
    if let Some(p) = match_between(
        s,
        "Ancestor directory of '",
        "' changed after verification (TOCTOU detected)",
    ) {
        return Some(format!(
            "'{}' の親ディレクトリが検証後に変化しました (TOCTOU 検出)",
            p
        ));
    }
    if let Some((p, was, now)) = match_three(
        s,
        "Path '",
        "' existence changed after verification (was ",
        ", now ",
        ")",
    ) {
        return Some(format!(
            "パス '{}' の存在状態が検証後に変化しました (以前: {}, 現在: {})",
            p, was, now
        ));
    }

    // --- argv_schema.rs ---
    if let Some(cmd) = match_between(s, "Command '", "' has no registered AgentSafe argv schema") {
        return Some(format!(
            "コマンド '{}' には登録済みの AgentSafe argv スキーマがありません",
            cmd
        ));
    }
    if let Some((cmd, op)) = match_two(
        s,
        "Command '",
        "' requires explicit operand (",
        ") under AgentSafe schema",
    ) {
        return Some(format!(
            "AgentSafe スキーマではコマンド '{}' に明示的なオペランド ({}) が必要です",
            cmd, op
        ));
    }
    if let Some((opt, cmd)) = match_two(
        s,
        "Option '",
        "' on '",
        "' is outside AgentSafe argv schema and requires approval",
    ) {
        return Some(format!(
            "'{}' のオプション '{}' は AgentSafe argv スキーマ外のため承認が必要です",
            cmd, opt
        ));
    }
    if let Some((flag, cmd)) = match_two(
        s,
        "Symlink-following flag '-",
        "' on '",
        "' requires approval (D-P0-08)",
    ) {
        return Some(format!(
            "'{}' のシンボリックリンク追跡フラグ '-{}' は承認が必要です (D-P0-08)",
            cmd, flag
        ));
    }
    if let Some(flag) = match_between(
        s,
        "Symlink-following flag '",
        "' on 'ls' requires approval (D-P0-08)",
    ) {
        return Some(format!(
            "'ls' のシンボリックリンク追跡フラグ '{}' は承認が必要です (D-P0-08)",
            flag
        ));
    }
    if let Some(flag) = match_between(
        s,
        "Symlink-following flag '",
        "' on 'stat' requires approval (D-P0-08)",
    ) {
        return Some(format!(
            "'stat' のシンボリックリンク追跡フラグ '{}' は承認が必要です (D-P0-08)",
            flag
        ));
    }
    if let Some(flag) = match_between(
        s,
        "Symlink-following find flag '",
        "' requires approval (D-P0-08)",
    ) {
        return Some(format!(
            "find のシンボリックリンク追跡フラグ '{}' は承認が必要です (D-P0-08)",
            flag
        ));
    }
    if let Some(arg) = match_between(
        s,
        "Continuous follow/wait option '",
        "' on 'tail' requires approval",
    ) {
        return Some(format!(
            "'tail' の継続追跡・待機オプション '{}' は承認が必要です",
            arg
        ));
    }
    if let Some(arg) = match_between(s, "Target '", "' for 'which' must be a bare command name") {
        return Some(format!(
            "'which' の対象 '{}' は単純なコマンド名である必要があります",
            arg
        ));
    }
    if let Some(arg) = match_between(
        s,
        "External-program option '",
        "' on 'rg' requires approval",
    ) {
        return Some(format!(
            "'rg' の外部プログラムオプション '{}' は承認が必要です",
            arg
        ));
    }
    if let Some(arg) = match_between(
        s,
        "Unsafe traversal/filter flag '",
        "' on 'rg' requires approval",
    ) {
        return Some(format!(
            "'rg' の危険な走査・フィルタフラグ '{}' は承認が必要です",
            arg
        ));
    }
    if let Some(arg) = match_between(s, "File-input option '", "' on 'grep' requires approval") {
        return Some(format!(
            "'grep' のファイル入力オプション '{}' は承認が必要です",
            arg
        ));
    }
    if let Some(sub) = match_between(
        s,
        "Pre-subcommand git option '",
        "' may alter external helpers/config and requires approval",
    ) {
        return Some(format!(
            "サブコマンド前の git オプション '{}' は外部ヘルパーや設定を変更し得るため承認が必要です",
            sub
        ));
    }
    if let Some(sub) = match_between(s, "Git subcommand '", "' is not in read-only allowlist") {
        return Some(format!(
            "Git サブコマンド '{}' は読み取り専用許可リストに含まれていません",
            sub
        ));
    }
    if let Some(arg) = match_between(
        s,
        "Git option '",
        "' may invoke external tools or write output and requires approval",
    ) {
        return Some(format!(
            "Git オプション '{}' は外部ツール呼び出しやファイル出力を行い得るため承認が必要です",
            arg
        ));
    }
    if let Some(arg) = match_between(s, "Git branch argument '", "' requires approval") {
        return Some(format!("Git ブランチ引数 '{}' は承認が必要です", arg));
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_en_passthrough_and_ja_preserves_identifiers() {
        let allowlist = "Command 'cargo' is outside the AgentSafe read-only allowlist (D-A2)";
        assert_eq!(localize_policy_reason(allowlist, Locale::En), allowlist);
        let ja = localize_policy_reason(allowlist, Locale::Ja);
        assert!(ja.contains("'cargo'"));
        assert!(ja.contains("(D-A2)"));
        assert!(ja.contains("許可リスト外"));

        let perm = "Recursive mass deletion via 'rm -r/-rf' is permanently blocked (D-B4)";
        let perm_ja = localize_policy_reason(perm, Locale::Ja);
        assert!(perm_ja.contains("'rm -r/-rf'"));
        assert!(perm_ja.contains("(D-B4)"));
        assert!(perm_ja.contains("恒久的にブロック"));

        let pipe = "Pipeline segment #2 is blocked: File creation/modification/deletion via 'tee' is forbidden in v1 (D-B4)";
        let pipe_ja = localize_policy_reason(pipe, Locale::Ja);
        assert!(pipe_ja.contains("#2"));
        assert!(pipe_ja.contains("'tee'"));
        assert!(pipe_ja.contains("(D-B4)"));
        assert!(pipe_ja.contains("ブロック"));

        let operand = "Command 'cat' requires explicit operand (at least one file path) under AgentSafe schema";
        let operand_ja = localize_policy_reason(operand, Locale::Ja);
        assert!(operand_ja.contains("'cat'"));
        assert!(operand_ja.contains("at least one file path"));
        assert!(operand_ja.contains("オペランド"));

        // Unknown / already localized strings pass through safely
        let custom = "既存理由テキスト (custom)";
        assert_eq!(localize_policy_reason(custom, Locale::Ja), custom);
    }
}
