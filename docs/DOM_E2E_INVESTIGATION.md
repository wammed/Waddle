# DOM E2E 基盤調査レポート（Step 9.8 / D-P9-06）

- 作成：2026-12-24
- 対象 HEAD：`add2fa8`
- 目的：Phase 10 での採否判断へ渡す判断材料の整理（本 Step では基盤の新規導入を行わない）

## 1. 既存 Playwright 2 スイートの棚卸し

設定ファイル：`playwright.config.ts`（`@playwright/test` `^1.66.1`、`workers: 1`、Vite 開発サーバ `http://127.0.0.1:5173` を自動起動、システム Chrome `/usr/bin/google-chrome-stable` を使用）。

| スイート | 実行コマンド | 対象・検証内容 | 現 HEAD 実行結果（2026-12-24） |
| --- | --- | --- | --- |
| Visual 回帰 | `npm run test:visual` | `tests/visual/index.html`（`harness.ts`）上の xterm.js Canvas 描画（TC-VISUAL-01〜03：Kitty Unicode Placeholder、Yazi/Ranger 枠整列、Neon テーマ）および `/`（TC-VISUAL-04：メインアプリシェル）のスクリーンショット比較（`maxDiffPixelRatio: 0.05`） | **4 passed (5.6s)**（ホスト Chrome 実行） |
| Memory / Leak 監査 | `npm run test:memory` | `/` に対して CDP（`Performance.getMetrics` / `HeapProfiler.collectGarbage`）で疑似大量ストリーム後のヒープ上限（300 MB）・DOM ノード上限（10,000）およびタブ生成・破棄後のリーク（TC-MEM-01〜02）を計測 | **2 passed (5.7s)**（ホスト Chrome 実行） |

### CI 組み込み状況と現行の制約

- `.github/workflows/ci.yml` の 4 ジョブ（`security`、`rust`、`frontend`、`build`）には Playwright スイートは**組み込まれていない**。ローカルの `pre-push` フック（`scripts/test-all.sh`）でのみ実行される。
- **Chrome 前提**：`executablePath: '/usr/bin/google-chrome-stable'` 固定。ブラウザダウンロードは不要だが、標準サンドボックスや最小コンテナ環境では Chrome が存在せず起動不可（現 HEAD 検証でもサンドボックス内は `/opt/google/chrome/google-chrome: No such file or directory` で失敗）。
- **スナップショットの環境依存**：フォントレンダリング／アンチエイリアス差により、Linux ローカル生成のベースライン PNG は `ubuntu-24.04` CI ランナーで差分が発生しやすい。
- **ポート固定**：`http://127.0.0.1:5173` 固定（並列実行や別 dev サーバ起動時に衝突しうる。`reuseExistingServer: true` だが、サンドボックス等では既存ポートと競合する）。
- **実アプリ非駆動**：`window.__TAURI_INTERNALS__` が存在しないブラウザ上で動くため、実 PTY・SQLite・承認フロー・IPC を伴う操作フローは検証していない。

## 2. 検証対象の切り分け

| 領域 | 例 | 必要基盤 |
| --- | --- | --- |
| **(a) コンポーネント／描画回帰** | xterm.js Canvas 描画、Kitty Graphics、テーマ配色、パネル単体のレイアウト崩れ | 既存 Playwright + 静的ハーネス（Vite dev サーバ） |
| **(b) 実アプリの操作フロー（E2E）** | 承認カード操作 → Resume → 実コマンド実行 → 履歴／Watchdog 表示、PTY 越しの Ctrl+C、ファイル／設定保存 | 実 Tauri アプリ駆動（`tauri-driver` + WebDriver）、または Tauri IPC モック層 + Playwright |

(a) と (b) は目的も必要基盤も異なるため、単一ツールで無理に兼ねないのが妥当。

## 3. 選択肢ごとの費用と制約

| 選択肢 | 検証できる範囲 | 導入・運用コスト | 主な制約・リスク |
| --- | --- | --- | --- |
| **A. 既存 2 スイートの CI 組み込み** | 描画回帰（4件）＋CDP メモリ監査（2件） | 低（ci.yml に 1 ジョブ追加、Chrome 導入と実行約 1〜2 分） | スナップショット PNG の環境差によるフレーク／更新コスト。実 IPC 操作フローは検証不可 |
| **B. ハーネスページの拡充**（`tests/visual` 延長） | 主要パネル（承認カード、Agent Run、Pipeline、履歴等）の状態別描画回帰 | 低〜中（静的フィクスチャ＋ハーネス HTML 追加） | 実 IPC／バックエンド配線バグは検出不能。スナップショット管理対象が増える |
| **C. Playwright + Tauri IPC モック** | フロント側の状態遷移・ボタン操作・IPC 呼び出し引数／応答ハンドリング（DOM 操作 E2E） | 中（`window.__TAURI_INTERNALS__` 互換モック層の整備と追随） | Rust バックエンド（ポリシー・チケット・PTY・DB）との実配線は検証しない。モックの陳腐化リスク |
| **D. `tauri-driver` による実アプリ E2E** | WebView + Rust + PTY + SQLite の真の End-to-End 操作フロー | 高（Linux は WebKitWebDriver 依存・Xvfb 等、ビルド時間が長い、macOS は非対応） | CI 実行時間が数倍に増大、OS 差・フレーク耐性が低い。macOS/Windows 互換の自動化が困難 |
| **E. 既存 Rust 通しテスト＋手順書ベース実機テストの維持** | バックエンド全段の契約／配線（Rust）＋実 GUI・実 LLM・実 PTY の体感確認（人間） | 現状維持（追加コストほぼゼロ） | フロント DOM の実操作リグレッションは自動検出できない（Vitest SSR テスト止まり） |

## 4. 手順書ベースの実機テストとの役割分担

| 層 | 担当 | 強み |
| --- | --- | --- |
| Rust ユニット／統合テスト | Step 9.4〜9.8 で整備済みのインメモリ／実 bash PTY 通しテスト | ポリシー、承認単回消費、監査、履歴、Watchdog 連携、SIGINT 分類の決定的な自動検証 |
| フロント Vitest + `tsc` | 既存単体・SSR テスト＋`npm run build` | ロジック・型整合・レンダリング破損の高速検出 |
| Playwright（(a) 描画・リーク） | 既存 2 スイート（＋必要に応じてハーネス拡充） | Canvas／Kitty Graphics／ヒープ／DOM リークの回帰検知 |
| 手順書ベース実機テスト（Phase 8/9 方式） | Phase 完了ゲート・リリース前 | 実 LLM、実 PTY、OS 依存の描画・フォーカス・体感品質の最終確認 |

## 5. Phase 10 への推奨案（決定は Phase 10 で実施）

1. **優先導入（推奨）**：**選択肢 A（既存スイートのうち `test:memory` を先行、またはフォント環境を固定した上での `test:visual` CI 化）＋ 選択肢 B（ハーネス拡充を必要なパネルに限定）**。
   - `test:memory` はピクセル比較を含まず環境差に強いため CI 組み込みコストが最小。
   - `test:visual` を CI に乗せる場合は、`ubuntu-24.04` 固定フォント／専用コンテナでベースラインを再生成してフレークを抑える。
2. **条件付き検討**：**選択肢 C（IPC モック + Playwright）** は、Phase 10 以降にフロント側の複雑な操作フロー（承認カード連係・複数パネル状態同期）の不具合が繰り返される場合に限定して導入する。
3. **見送り推奨**：**選択肢 D（`tauri-driver`）** は、ビルド・実行コストと WebKitWebDriver 制約（特に macOS 非対応・CI 不安定性）が高く、現状の Rust 実 PTY 統合テスト＋手順書ベース実機テストとの費用対効果が見合いにくい。
