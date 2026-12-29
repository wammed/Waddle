<div align="center">

# 🐧⚡ Waddle
### 完全ローカルAI統合型 次世代 Linux ターミナルエミュレータ

![Banner](images/waddle-banner1.svg)

[![Built with Tauri](https://img.shields.io/badge/Tauri-2.0-24C8D8?style=for-the-badge&logo=tauri&logoColor=white)](https://tauri.app/)
[![Rust](https://img.shields.io/badge/Rust-1.80+-orange?style=for-the-badge&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![React](https://img.shields.io/badge/React-19-61DAFB?style=for-the-badge&logo=react&logoColor=black)](https://react.dev/)
[![Ollama](https://img.shields.io/badge/Ollama-Local_AI-white?style=for-the-badge&logo=ollama&logoColor=black)](https://ollama.com/)
[![Platform](https://img.shields.io/badge/Platform-Linux_(Wayland_/_X11)-FCC624?style=for-the-badge&logo=linux&logoColor=black)](https://www.kernel.org/)
[![Tested On](https://img.shields.io/badge/Tested_On-CachyOS_(COSMIC)-00C49F?style=for-the-badge&logo=archlinux&logoColor=white)](#environment-notice)
[![Vibe Coding](https://img.shields.io/badge/Built_with-AI_Vibe_Coding-8A2BE2?style=for-the-badge&logo=sparkles&logoColor=white)](#vibe-coding)
[![License: MIT](https://img.shields.io/badge/License-MIT-green?style=for-the-badge)](LICENSE)

<p align="center">
  <strong>超高速 PTY ターミナル × 完全ローカル AI（Ollama） × 簡易内蔵エディタ × 背景壁紙カスタマイズ</strong><br>
  外部クラウドにデータを一切送信しない、プライベートかつインテリジェントな Linux 向けターミナルエミュレータ
</p>

<p align="center">
  <a href="README.md">English</a> | <strong>日本語</strong>
</p>

</div>

---

<a id="environment-notice"></a>
> [!WARNING]
> ### 動作環境に関する重要なご注意 (Environment Notice)
> 本アプリケーション（Waddle）の開発、動作検証、および自動/手動テストは、すべて **CachyOS の COSMIC Desktop Environment** 上で行われております。  
> **他のデスクトップ環境（KDE Plasma, GNOME, XFCE 等）や他のディストリビューションでは動作確認が取れておりません。** 環境固有のウィンドウマネージャー、コンポジター、Wayland 挙動、フォントレンダリング等の差異により、一部の表示や挙動が異なる可能性があります。

---

## 📸 スクリーンショット

| 🐧 超高速ターミナル & レイアウト選択 | 🤖 Agent モード（承認ゲート付き実行） |
| :---: | :---: |
| ![ターミナル画面とレイアウト選択](images/screenshots/waddle-ss01.jpg) | ![Waddle Dock の Agent Run](images/screenshots/waddle-ss02.jpg) |
| *CachyOS、Fish Shell、Powerline Nerd Fonts、ファイルツリー、透過壁紙 & 10種の分割レイアウト選択* | *Waddle Dock の Agent タブ：ステップ計画、セッションロック、ポリシー理由・副作用表示付きの明示的承認カード* |

| 🔗 ビジュアルパイプラインビルダー (`Ctrl + Shift + P`) | 📝 簡易内蔵コードエディタ (`Ctrl + E`) |
| :---: | :---: |
| ![Waddle Dock の Pipeline ビルダー](images/screenshots/waddle-ss03.jpg) | ![内蔵コードエディタ](images/screenshots/waddle-ss04.jpg) |
| *Waddle Dock の Pipeline タブ：ステージ編集、プリセット、コマンドプレビュー、実行結果（LLM 呼び出し 0 回）* | *ターミナル・ファイルツリー併設の内蔵エディタ（複数タブ、読み取り専用保護、プレビュー、AI 編集、ワンクリック実行）* |

---

## 🚀 クイックスタート (Quick Start)

### 1. 必要環境

- **検証済み動作環境**: **CachyOS + COSMIC Desktop Environment**
  - *※ KDE Plasma, GNOME, XFCE 等の他環境や他ディストリビューションでは動作未検証です。*
- [Rust (Cargo)](https://rustup.rs/) (1.80 以上、最新 Stable 推奨 / 実機検証: 1.98.1)
- [Node.js & npm](https://nodejs.org/) (Node 22.18 以上、推奨: Node 24 LTS)
- **Tauri 2.0 / WebKitGTK システムビルド依存パッケージ**:
  - **Arch Linux / CachyOS**:
    ```bash
    sudo pacman -S base-devel webkit2gtk-4.1 openssl
    ```
  - **Debian / Ubuntu / Pop!_OS**:
    ```bash
    sudo apt install build-essential libwebkit2gtk-4.1-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev
    ```
  - *※ 詳細は [Tauri 2.0 Linux 前提パッケージガイド](https://v2.tauri.app/start/prerequisites/#linux) を参照*
- [Ollama](https://ollama.com/) (完全ローカル AI エンジン)
- **Nerd Fonts (推奨)**: Waddle はフォントを同梱しません。グリフやアイコンを最適に描画するため、ホスト OS に JetBrainsMono NF、FiraCode NF 等のインストールを推奨します（詳細は[ライセンス条項](#フォントおよびライセンスについて-fonts--licensing)参照）。

### 2. ローカル AI バックエンドのセットアップ (Ollama / OpenAI 互換)

Waddle は **Ollama** に加え、**LM Studio** や **llama.cpp**（`llama-server`）等のローカル **OpenAI 互換** サーバにも対応しています。エンドポイントは `http(s)://127.0.0.1:<1024..=65535>` のみに厳格制限されています（既定値：Ollama `http://127.0.0.1:11434`、OpenAI 互換 `http://127.0.0.1:1234/v1`）。

```bash
# Ollama デーモンを起動
ollama serve

# 推奨モデル（軽量・高速）をダウンロード
ollama pull llama3.2

# またはコーディング特化モデル
ollama pull qwen2.5-coder
```

> 📖 **OpenAI 互換バックエンド（LM Studio / llama.cpp）の設定方法、モデル選択、資格情報の保存先（`ai_credentials.json`）については [docs/FEATURES.ja.md §9](docs/FEATURES.ja.md#9--ローカル-ai-バックエンドollama--openai-互換--行バッファリングストリーミング) を参照してください。**

### 3. 開発モードでの起動

```bash
# リポジトリのクローン
git clone https://github.com/wammed/Waddle.git
cd Waddle

# 依存パッケージのインストール & 開発サーバー起動
npm install
npm run tauri dev
```

### 4. ローカルインストール（$HOME/.local/bin & COSMIC ランチャー登録）

リリースバイナリを `$HOME/.local/bin/waddle` に配置し、COSMIC ランチャー（およびドック・アプリライブラリ）にアプリアイコンと `.desktop` エントリを登録するインストールスクリプトが用意されています。

```bash
# ワンライナーでバイナリ配置・アイコン登録・キャッシュ更新を実行
./install.sh

# または npm スクリプト経由で実行
npm run install:local

# ソースコードから最新リリースバイナリを強制再ビルドしてインストールする場合:
./install.sh --build
```

**スクリプトが自動で行う処理:**
- 📦 **バイナリ配置**: `src-tauri/target/release/waddle` を `$HOME/.local/bin/waddle` へインストール（実行権限 `755`）。
- 🎨 **アイコン配置**: 最新の高解像度アイコン（`public/waddle-icon.svg`）に基づき、`$HOME/.local/share/icons/hicolor/` 配下に scalable SVG および各解像度（16px 〜 512px）の PNG アイコンを配置。
- 🚀 **デスクトップエントリ作成**: `$HOME/.local/share/applications/waddle.desktop` および `com.waddle.terminal.desktop` を生成。
- 🔄 **システムキャッシュ更新**: `update-desktop-database`、`gtk-update-icon-cache`、`gtk4-update-icon-cache` を実行し、COSMIC デスクトップ環境のランチャーやドックへ即座に反映。

> 💡 **起動方法**: インストール完了後、COSMIC ランチャー（`Super` キー）またはアプリケーションライブラリから **"Waddle"** を検索して起動できます。また、ターミナルから `waddle` コマンドでも起動可能です（`$HOME/.local/bin` が `$PATH` に含まれている必要があります）。

### 5. プロダクションビルド & ローカル Pacman パッケージング

Waddle の配布形態は **ソースコードのみ公開**（ビルド済みバイナリ・パッケージの公式配布は行いません）です。以下のスクリプトは Arch Linux / CachyOS 環境でのローカルビルド・インストール用です：

```bash
# Arch Linux 向けネイティブ Pacman パッケージ (.pkg.tar.zst) をローカルビルド
npm run package

# ローカルビルドしたパッケージのインストール (Arch Linux / CachyOS / Manjaro):
sudo pacman -U src-tauri/target/release/bundle/pacman/waddle-1.0.0-1-x86_64.pkg.tar.zst
```
*スタンドアロン実行ファイル出力先: `src-tauri/target/release/waddle` (~18 MB)。*

---

## 💡 主な特徴 (Features)

- 🤖 **100% 完全ローカル AI**: Ollama をバックエンドとし、クラウド通信ゼロでコマンド生成（`Ctrl + K`）、自律型エラー監視（Watchdog）、コンテキスト認識チャットを提供。
- ⚡ **超低遅延 PTY コア**: 32KB 出力コアレッシングとカーネル協調フロー制御により、大量ストリーミング時でも応答性を維持します。メモリ使用量は負荷によって変わります（既知の制限を参照）。自動メモリ監査では、テストハーネスのヒープ 300MB／DOM 10,000 を上限として回帰を検出しています。
- 📝 **設定ファイル特化・安全設計の内蔵エディタ (`Ctrl + E`)**: dotfiles や YAML/JSON 等の安全な編集に特化。Monaco 不採用の超軽量デュアルレイヤー、ReDoS 排除、UID 所有権検証、最大 6 世代 AutoSave を完備。
- 🪟 **柔軟なマルチペイン分割**: 1〜4 画面（全10プリセット）に対応し、キーボードや境界線ドラッグによるリサイズ・スワップ・ズーム（`Alt + Z`）をサポート。
- 🖼️ **Kitty 画像プロトコル完全対応**: `yazi`, `ranger`, `fastfetch` 等の CLI/TUI ツールからの画像描画を完全サポート。安全なサンドボックスで DoS を防御。
- 🛡️ **Rust コア集約セキュリティ境界 (`CommandPolicy`)**: 全コマンドを `Safe`, `Review`, `Block` で機械的判定。ローカル限定 AI エンドポイント隔離（`127.0.0.1` 許可リスト・`.no_proxy()`・リダイレクト拒否）やリアルタイム機密情報マスク（`SecretMasker`）を内蔵。
- 🎨 **全22種のネオンテーマ & 背景壁紙**: 透過・ぼかしのリアルタイムプレビュー、ホスト OS の Nerd Fonts による美しいターミナル描画。

> 📖 **全 24 機能の詳細解説や内蔵エディタの機能制限マトリクスは [💡 機能仕様書 (docs/FEATURES.ja.md)](docs/FEATURES.ja.md) をご覧ください。**

---

## ⌨️ 主なショートカットキー

| ショートカット | 動作内容 |
| :--- | :--- |
| `Ctrl + K` | **Waddle Dock（Chat タブ・コマンド生成モード）** を開閉 |
| `Ctrl + E` | **簡易内蔵エディタ** の表示/非表示を切り替え |
| `Ctrl + B` | **ファイルツリー サイドバー** の表示/非表示を切り替え |
| `Alt + 1 ~ 4` | レイアウト切り替え（**1画面、左右2分割、左メイン3分割、2×2グリッド**） |
| `Alt + Z` | 分割ペインの **最大化（ズーム） / 復元** |
| `Ctrl + T` / `Ctrl + W` | 新規ターミナルタブを開く / 現在のタブを閉じる |
| `Ctrl + Shift + H` | **Waddle Dock** の **履歴タブ** を開く |
| `Ctrl + Shift + F` | **ターミナルログ検索** バーの開閉 |
| `Ctrl + ,` | **設定画面**（テーマ、フォント、AI、壁紙、言語等）を開く |

> 📖 **エディタ編集キー、クリップボード同期、ペイン微調整などの全ショートカット一覧は [⌨️ ショートカットキー & 操作ガイド (docs/SHORTCUTS.ja.md)](docs/SHORTCUTS.ja.md) をご覧ください。**

---

## 📚 ドキュメントポータル (Documentation)

Waddle の詳しいアーキテクチャや技術ドキュメントは `docs/` およびリポジトリ直下に整理されています：

- **[📚 ドキュメンテーションポータル (docs/PORTAL.ja.md)](docs/PORTAL.ja.md)**: 全技術ドキュメントの総合目次・ハブ
- **[💡 機能仕様書 (docs/FEATURES.ja.md)](docs/FEATURES.ja.md)**: 全24機能の網羅的な技術仕様 & 設計思想
- **[⌨️ ショートカットキー操作ガイド (docs/SHORTCUTS.ja.md)](docs/SHORTCUTS.ja.md)**: キーバインドの完全リファレンス
- **[📐 アーキテクチャ解説 (docs/ARCHITECTURE.ja.md)](docs/ARCHITECTURE.ja.md)**: PTYコア、IPC境界、プロセス管理の内部機構
- **[🛡️ セキュリティポリシー (docs/SECURITY.ja.md)](docs/SECURITY.ja.md)**: 脅威モデル、多層防御、ローカル限定 AI エンドポイント隔離（`127.0.0.1` 許可リスト・`.no_proxy()`・リダイレクト拒否）
- **[📄 ライセンスおよびサードパーティ通知 (LICENSES.ja.md)](LICENSES.ja.md)**: ソース配布方針、依存クレート管理（`cargo-deny`）、フォント規約
- **[🛡️ IP デューデリジェンス記録書 (IP_COMPLIANCE.ja.md)](IP_COMPLIANCE.ja.md)**: アイコン意匠プロヴェナンス、類似性検証、IPデューデリジェンス記録
- **[🎨 アイコンデザイン・IPレビュー履歴 (ICON_DESIGN_HISTORY.ja.md)](ICON_DESIGN_HISTORY.ja.md)**: Waddle アイコンのAI生成・類似性監査履歴

---

## 🧪 テスト & 品質保証

Waddle は、単一コマンド・Git フック（Lefthook）・GitHub Actions CI（6 ジョブ：`Security & Dependency Audit`、`Rust Backend Tests & Clippy`、`Frontend Unit & Coverage`、`Build Verification`、`Playwright Memory Audit`、`Playwright Visual Regression`）で連動する多層テストパイプラインを備えています：

```bash
# 全自動テストパイプラインの実行 (Security + Unit/Coverage + Visual + Memory)
npm run test:all

# 各個別テストの実行
npm run test:unit      # Vitest (カバレッジ計測) + Cargo test
npm run test:security  # Gitleaks + Secretlint + cargo-audit + cargo-deny + security_regression
npm run test:visual    # Playwright 視覚的回帰スナップショット
npm run test:memory    # Playwright CDP メモリ & DOM リーク監査
```

---

## ⚠️ 既知の制限

以下は極端な合成出力負荷の計測（Step 10.6、HEAD `c2dc182`）で確認された制限事項であり、通常のビルド・テスト・対話利用の範囲では観測されていません：

- **大量出力継続時のメモリ増大**: 複数ペインで大量行を高速に出力し続けると（例：4 ペイン連続洪水）、Web プロセスのメモリ使用量が大きく増えることがあります（実測ピーク PSS 合計 約 3.26GB）。出力停止後もアイドル水準まで完全には戻りません（実測 約 758MB で横ばい、アイドル時 約 532MB）。
- **出力洪水中の表示遅延**: 上記の状況では打鍵の表示が追いつかなくなることがあります。`Ctrl+C` による中断は有効です。

---

<a id="vibe-coding"></a>
## 🤖 このプロジェクトについて (AI Vibe Coding)

> [!IMPORTANT]
> ### 💡 AI Vibe Coding による開発
> **Waddle** は、**Google DeepMind の Antigravity (Gemini)** との対話的ペアプログラミング（AI Vibe Coding）によって作成されたプロジェクトです。
> 人間による設計方針・アイデアの提示と、AI による実装・デバッグ・最適化のフローを組み合わせ、低レイヤの Rust PTY プロセス管理、Linux `/proc/<pid>/cwd` によるリアルタイムパス追跡、WebKitGTK 最適化、React 19 フロントエンド、透明 xterm.js レンダリング、ローカル Ollama ストリーミングクライアント、簡易コードエディタに至るまでフルスクラッチで実装されました。

---

## 📄 ライセンス

本プロジェクトは [MIT License](LICENSE) のもとで公開されています。

詳細なライセンス方針、サードパーティ製依存関係の管理、およびアセットのプロヴェナンス記録については以下を参照してください：

* **[ライセンスおよびサードパーティ通知 (LICENSES.ja.md)](LICENSES.ja.md)**: ソースコードのみの配布方針、サードパーティ製クレート・パッケージのライセンス適合性（`cargo-deny` によるパーミッシブポリシー準拠）、GTK3 / WebKitGTK などシステム共有ライブラリの動的リンク解決、および再配布向けパッケージング時のライセンス抽出手順。
* **[アイコンデザイン・IPデューデリジェンス記録 (IP_COMPLIANCE.ja.md)](IP_COMPLIANCE.ja.md)**: Waddle アイコンの由来、類似性監査結果、および知的財産デューデリジェンス記録。
* **[アイコンデザイン・IPレビュー履歴 (ICON_DESIGN_HISTORY.ja.md)](ICON_DESIGN_HISTORY.ja.md)**: Waddle のAIアイコン生成および類似性レビュー履歴の記録。

アプリ内の設定画面「About / ライセンス」（`Ctrl + ,`）からも主要OSSへの謝辞や正式ライセンス文書への導線を確認できます。

### フォントおよびライセンスについて (Fonts & Licensing)

Waddle は **Nerd Fonts をサポートしていますが、フォントファイルの同梱・再配布は行っていません**。

本アプリケーションは、ローカルの `font-family` 宣言を通じてユーザーのホスト OS にインストールされたフォントを参照します。Nerd Font プリセットやアイコン・グリフを利用する場合は、ユーザー自身でホスト OS にフォントをインストールしてください。設定との最適な互換性を得るため、Waddle のプリセットに登録されている以下のフォントファミリの利用を推奨します：

* JetBrains Mono / JetBrainsMono Nerd Font
* MesloLGS NF / MesloLGS Nerd Font
* Fira Code / FiraCode Nerd Font
* Hack / Hack Nerd Font
* Cascadia Code / CaskaydiaCove Nerd Font
* Source Code Pro / SauceCodePro Nerd Font
* Symbols Nerd Font Mono / Symbols Nerd Font

また、Waddle は `Inter`、`Outfit`、`system-ui`、プラットフォーム標準の sans-serif / monospace などの標準システム UI フォントスタックもサポートしています。

これらのフォントファイルは **Waddle のソースリポジトリや配布パッケージには含まれていません**。サードパーティ製フォントをインストールするユーザーは、各フォントのライセンスに従って取得・使用する責任を負います。

Waddle はこれらのフォントバイナリを再配布しないため、個別のフォントライセンスは Waddle の配布物には含まれません。

<p align="center">
  Crafted via <strong>AI Vibe Coding</strong> 🐧⚡ · Built with ❤️ for Linux Developers
</p>
