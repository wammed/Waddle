# Security Policy / セキュリティポリシー

[English](#english) | [日本語](#japanese)

> For Waddle's detailed threat model, defense-in-depth architecture, and security specifications, see [docs/SECURITY.ja.md](docs/SECURITY.ja.md).

---

<a id="english"></a>
## English

### Supported Versions

Waddle is an independently maintained open-source project. Security fixes are provided on a best-effort basis for the latest release and the `main` branch only.

| Version | Supported |
| --- | --- |
| Latest release / `main` | :white_check_mark: |
| Older releases | :x: |

### Reporting a Vulnerability

**Please do not report security vulnerabilities through public GitHub issues, discussions, or pull requests.**

Instead, please report them privately using GitHub's Private Vulnerability Reporting feature:

* **Private report form:** [Report a vulnerability](https://github.com/wammed/Waddle/security/advisories/new)
  (or go to the **Security** tab -> **Advisories** -> **Report a vulnerability**)

To help triage the issue efficiently, please include:

1. A clear description of the vulnerability and its security impact
2. Concrete, reproducible steps or a minimal proof of concept (PoC)
3. Your environment details (Linux distribution, desktop environment, shell, and Waddle version / commit SHA)
4. Suggested mitigation or fix, if you have one

### Response Expectations

Because Waddle is maintained individually, response times are best-effort with no formal SLA, and there is currently no bug bounty program. Confirmed vulnerabilities will be coordinated and patched privately before public disclosure.

### Scope

#### In Scope
* Bypassing Rust-side trust boundaries (`CommandPolicy` / `AgentReview`) via IPC, shell parsing mismatches, or prompt injection
* Bypassing local-only AI endpoint restrictions (`127.0.0.1` enforcement, SSRF / DNS pinning / redirect / proxy protections)
* Bypassing built-in editor (`Ctrl+E`) security boundaries (editing outside `$HOME`, UID/symlink validation bypasses, reading blocked credentials or kernel virtual filesystems)
* Kitty Graphics Protocol sandbox bypasses (path traversal, unsafe file handling, or denial-of-service via malformed payloads)
* Leakage of sensitive data bypassing `SecretMasker` into AI prompts or stored logs

#### Out of Scope
* Arbitrary command execution intentionally initiated by the user in their own interactive shell (inherent to a terminal emulator)
* Upstream vulnerabilities solely within third-party dependencies or runtimes (e.g., Tauri, WebKitGTK, Ollama, or local LLM model behavior) unless specifically exploitable through Waddle's integration
* UI/rendering glitches or non-security compatibility bugs on untested desktop environments outside CachyOS + COSMIC DE (please open a regular issue instead)
* Automated scanner outputs or AI-generated reports without a verified, reproducible PoC

---

<a id="japanese"></a>
## 日本語

### サポート対象バージョン

Waddle は個人開発のオープンソースプロジェクトです。セキュリティ修正は最新リリースおよび `main` ブランチのみを対象に、ベストエフォートで提供します。

| バージョン | サポート状況 |
| --- | --- |
| 最新リリース / `main` | :white_check_mark: |
| 過去のリリース | :x: |

### 脆弱性の報告方法

**セキュリティ上の脆弱性は、公開の GitHub Issue・Discussions・Pull Request には投稿しないでください。**

GitHub の Private Vulnerability Reporting（非公開の脆弱性報告）機能からご報告ください。

* **非公開報告フォーム:** [脆弱性を報告する](https://github.com/wammed/Waddle/security/advisories/new)
  （リポジトリ上部の **Security** タブ → **Advisories** → **Report a vulnerability** からも開けます）

円滑な確認のため、可能な範囲で以下の情報を含めてください。

1. 脆弱性の概要と想定されるセキュリティ影響
2. 再現手順または最小限の検証コード（PoC）
3. 動作環境（Linux ディストリビューション、デスクトップ環境、使用シェル、Waddle のバージョンまたはコミット SHA）
4. 修正案や緩和策（お分かりの場合）

### 対応方針

個人でのメンテナンスのため対応期限（SLA）の保証およびバグバウンティ制度はありませんが、報告内容は確認のうえベストエフォートで対応します。再現・影響が確認された脆弱性は、修正準備が整うまで非公開で調整し、修正後に公開します。

### 対象範囲（スコープ）

#### 対象（In Scope）
* IPC・シェル解釈の差異・プロンプトインジェクション等による Rust 側信頼境界（`CommandPolicy` / `AgentReview`）の迂回
* ローカル専用 AI 接続制限（`127.0.0.1` 限定、SSRF・DNS Pinning・リダイレクト・プロキシ迂回防御）の突破
* 内蔵エディタ（`Ctrl+E`）の権限・パス境界の迂回（`$HOME` 外の編集、UID／シンボリックリンク検証の突破、機密ファイルや仮想 FS の読み取り）
* Kitty Graphics Protocol サンドボックスの迂回（パストラバーサル、一時ファイルの不安全な処理、不正ペイロードによる DoS）
* `SecretMasker` をすり抜けて機密情報が AI プロンプトや保存ログへ露出する不具合

#### 対象外（Out of Scope）
* ユーザー自身が対話シェル上で意図的に実行する任意コマンド（ターミナルエミュレータの本来の仕様）
* Waddle の統合実装に起因しないサードパーティ基盤・ランタイム単体の脆弱性（Tauri、WebKitGTK、Ollama、ローカル LLM モデルの出力内容など）
* 検証環境（CachyOS + COSMIC DE）以外での描画崩れやセキュリティ影響のない互換性不具合（通常の Issue でご報告ください）
* 再現可能な PoC を伴わない自動スキャナー出力や AI 生成レポート