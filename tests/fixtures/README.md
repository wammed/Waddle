# Shared Test Fixtures

## `secret_masker_vectors.json`

- **Single Source of Truth**: This file is the canonical test vector specification shared by:
  - Rust正本 (`src-tauri/src/secret_masker.rs`: `mask_all`)
  - TypeScript版 (`src/services/secretMasker.ts`: `maskSecrets`)
- **Rule Changes**:
  - ルール追加・変更時は **本フィクスチャへのベクタ追加が必須** です。
  - **ベクタが正であり、Rust / TS の両実装がベクタに合わせる**（片方の実装のバグに合わせてベクタを曲げない）。
- **Schema**:
  - `id`: 一意なベクタ ID
  - `rule`: 対象ルール名（または `Negative` / `Idempotency` / `Composite`）
  - `input`: マスク前入力文字列
  - `expected_masked`: 期待されるマスク後文字列
  - `expected_count`: 期待される置換件数 (`redaction_count` / `count`)
