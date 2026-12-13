# アイコンデザイン・IPレビュー履歴

<p align="center">
  <a href="docs/PORTAL.ja.md">ドキュメンテーションポータル</a> | <a href="ICON_DESIGN_HISTORY.md">English</a> | <strong>日本語</strong>
</p>

> **公開リポジトリ記録**
>
> 本ドキュメントは、**Waddle** で使用するアイコンについて、開発履歴、AIを用いた類似性レビュー、
> デザイン変更、およびプロヴェナンス（由来）を記録するものです。
>
> **対象範囲と限界:** 本ドキュメントはプロジェクトの開発履歴およびデューデリジェンス記録であり、
> 法的意見、商標クリアランス、著作権クリアランス、意匠権クリアランス、または第三者の権利が
> 関係しないことを保証するものではありません。本文中に登場する「Zero Risk」「Approved」
> 「完全適合」等の断定的な表現は、履歴として保存されたAI生成レビューの出力であり、
> **本ドキュメントにおける法的結論として採用するものではありません**。
>
> 本ドキュメントの目的は、アイコンのデザインおよびプロヴェナンスの過程を透明かつ追跡可能な
> 形で記録することです。

## 公開記録の読み方

- **過去のAI出力**は、プロヴェナンスのために必要な範囲で履歴として保存しています。これを法的助言や、プロジェクトが法的クリアランスを取得したことを示す記述として解釈しないでください。
- **プロジェクトによる対応**は、類似性に関する懸念が確認された際に、どのデザイン要素を削除・維持・再設計したかという観点から記録しています。
- **現在のリポジトリ向け記録**は [IP_COMPLIANCE.ja.md](IP_COMPLIANCE.ja.md) です（2026-10-31 付の最新 CRT スクリーン × PTY パルス波形への刷新内容はそちらを参照してください）。

# Waddle アイコンAI生成・知的財産（IP）監査履歴

本ドキュメントは、Geminiとの初期の対話からアイコンの類似性レビュー、要約ドキュメントの作成、
外部レビューを経て標準化された `IP_COMPLIANCE.md`（2026-09-28 確定版）に至るまでのプロセスを
時系列に沿って記録した履歴です。

## 1. デザイン方針と監査基準

- **デザイン方針:**
  - Linux Wayland / COSMIC デスクトップ環境に調和し、既存 OS マスコットや他社ターミナルエミュレータとの視覚的混同を避けたクリーンな意匠を採用する。
- **IPコンプライアンス（由来証明）管理:**
  - AI生成物特有の権利問題や配布・ストア審査（Flathub、COSMIC Store等）での他者資産との誤認・混同を防ぐため、プロヴェナンス（生成由来・監査結果）を記録した `IP_COMPLIANCE.md` / `IP_COMPLIANCE.ja.md` をリポジトリに配備する。

## 2. Waddle の経緯・類似性指摘・再生成評価

### Waddle（完全ローカルAI統合型 次世代Linuxターミナルエミュレータ）

#### 1. 初回生成と類似性指摘

- **初期デザイン:** 青/緑系の「W」の文字を背景に、両手を広げたLinuxペンギン（Tux）と稲妻を配置。
- **Geminiによる類似性指摘:**
  - **WSL (Windows Subsystem for Linux):** 「W＋Tux」の構図がWSL関連のビジュアルアイデンティティと強く類似すると評価された。
  - **WezTerm:** ターミナルエミュレータというカテゴリと頭文字「W」が比較対象として挙げられた。
- これらはAIによる視覚的比較結果であり、法的な侵害判断ではありません。

#### 2. 再生成の経緯（2026-09-28 確定版時点）

- **ペンギンの完全排除:** WSLとの混同要因として認識されたTuxを削除。
- **ターミナルプロンプト統合案:** 単純な「W」をやめ、Linuxターミナルの入力プロンプト（`>`）やコードラインを組み合わせた幾何学的ラインで「W」のシルエットを再構築。
- **要素の統合とフラット化:** 中央にローカルAIと高速処理を象徴するミニマルな稲妻シンボルを配置し、完全なマット質感・チャコールグレー単色背景へ統一。
- *（その後 2026-10-31 に、[IP_COMPLIANCE.ja.md](IP_COMPLIANCE.ja.md) に記載のとおり「W」文字モチーフ自体も廃した CRT スクリーン × PTY パルス波形デザインへ全面刷新済み。）*

#### 3. 再生成アイコンの評価

- **当時のAI評価:** WSLとの視覚的な関連を生じさせる要素が減少したと評価された。
- Tuxモチーフはアイコン意匠から完全に削除された。

## 3. 外部レビューによる改訂経緯（初期ドラフトから確定版への移行）

要約ドキュメント作成後、GitHubなどのオープンソースリポジトリへ配備する前に、
法務および知的財産デューデリジェンスの観点から外部レビューが実施されました。

### AI特有の法的過言の整理

初期ドラフト内の「Zero Risk」「Approved」「完全適合」といった表現は、Geminiが生成した会話上の
定性的な表現であり、包括的な全世界商標調査や弁理士・弁護士による法的意見書を意味するものでは
ないことが確認されました。

そのため、これらの表現は履歴資料として保持する一方、リポジトリの正式な記録では法的結論として
採用しない方針としました。

### Scope & Limitations の明確化

`IP_COMPLIANCE.md` は、以下を目的とするデューデリジェンス記録として整理されています。

- デザインの由来（Provenance）
- 類似性レビューの履歴
- 類似性を踏まえて実施したデザイン変更
- 第三者資産・ブランド要素の取り扱い
- AI支援レビューの限界

これらは包括的な法的クリアランスを意味しません。

## 4. 変更後・標準化ベースライン（2026-09-28）

外部レビューに基づいて整理された公開用記録では、AIによる断定的な法的表現を採用せず、
事実ベースの記述へ統一しています。

- 初期案では W＋Tux を使用。
- Gemini によるレビューで WSL 関連の視覚的類似性が指摘された。
- Tux を削除し、`>` プロンプトやコードラインを基礎とする W へ再設計（さらに 2026-10-31 に [IP_COMPLIANCE.ja.md](IP_COMPLIANCE.ja.md) の CRT スクリーン × PTY パルス波形デザインへ移行）。
- AI による評価・検証は `IP_COMPLIANCE.md` では法的結論として採用しない。

## 5. 記録の役割分担

Waddle のアイコン関連記録は、次の2層で管理します。

```text
ICON_DESIGN_HISTORY.md
ICON_DESIGN_HISTORY.ja.md
    ↓
Waddle の公開用デザイン変更・プロヴェナンス履歴

IP_COMPLIANCE.md
IP_COMPLIANCE.ja.md
    ↓
Waddle における現在の公開用 Due Diligence Record
```

これらの文書はそれぞれ目的が異なります。AIによる過去の評価を保存することと、
プロジェクトとして現在採用している法的立場を区別することを意図しています。

## 6. 2026-09-28 時点の `IP_COMPLIANCE.md` ベースライン（参考保存版）

以下は外部レビューに基づき策定された 2026-09-28 時点のベースライン原文です（2026-10-31 改訂の現行アイコン仕様・最新レビュー記録は [IP_COMPLIANCE.ja.md](IP_COMPLIANCE.ja.md) を参照してください）。

```markdown
# Icon Design & IP Compliance Due Diligence Record

This document records the provenance, design-review history, and IP due-diligence process for the **Waddle** application icon.

> **Scope:** This is a project provenance and due-diligence record. It is not a legal opinion, trademark clearance, or guarantee that no third-party rights are implicated.

## 1. Asset & Provenance

- **Application:** Waddle
- **Purpose:** Linux / COSMIC-oriented AI-integrated terminal emulator.
- **Generation method:** AI-assisted image generation and iterative refinement using Google Gemini.
- **Current design language:** Flat geometric matte styling with terminal/CLI elements.
- **Current visual concept:** A custom **W** constructed from terminal-prompt/code-like geometric segments, with a central lightning symbol.

## 2. Design Review History

### Initial concept

The initial Waddle icon combined a large W with a Linux Tux penguin and a lightning symbol.

The Gemini-assisted review identified a strong visual similarity between the W + Tux composition and WSL-related visual identity.

This was treated as a design-collision concern rather than as a definitive legal infringement finding.

### Revision

The project removed the penguin/Tux element and adopted a terminal-oriented design:

- the W is reconstructed from CLI prompt/code-like geometry;
- the `>` prompt concept is integrated into the letterform;
- the lightning symbol communicates AI/high-speed functionality;
- the visual treatment is matte and minimal.

This change deliberately moves the icon away from the earlier W + Tux composition.

## 3. Similarity Review

| Reference | Observation | Project action |
| :--- | :--- | :--- |
| WSL / Windows Subsystem for Linux | Gemini identified a strong similarity in the earlier W + Tux composition. | Removed Tux and rebuilt the W using terminal-oriented geometry. |
| WezTerm | Same broad terminal-emulator category and W initial. | Current icon uses a distinct geometric W built from CLI prompt segments. |
| Alacritty / other terminal applications | Same general software category. | No known direct reuse of their branding was identified in the recorded review. |

## 4. Current Design Rationale

The current icon is based on the application's own name and function:

- **W** → Waddle;
- **`>` / terminal geometry** → terminal emulator;
- **lightning** → local AI / high-performance behavior.

The previous Tux mascot was intentionally removed as part of the design revision.

## 5. AI-Assisted Review Limitations

The Gemini conversation contains strong wording such as “zero risk,” “fully compatible,” and similar conclusions. Those statements are preserved as part of the historical source record but are not adopted here as legal conclusions.

The visual review was not a comprehensive trademark, copyright, design-right, or unfair-competition clearance.

No claim is made that no third-party mark anywhere in the world is similar to the current design.

## 6. Record Keeping

The detailed Gemini conversation is retained separately as the underlying development/provenance record.

This document is the concise public-facing record and should be updated if the icon changes materially.

## 7. Current Status

**Status:** The current icon uses the revised terminal-prompt W design without the earlier Tux element.

**Review date:** 2026-09-28
```

## 7. 更新方針

以下の場合には、この文書および [IP_COMPLIANCE.ja.md](IP_COMPLIANCE.ja.md) を更新します。

- Waddle アイコンの主要な構造・意匠を変更した場合
- 新たな第三者資産を使用した場合
- 新たな類似性・ブランド上の懸念を確認した場合
- 既存のプロヴェナンス情報を修正・補足する必要が生じた場合
