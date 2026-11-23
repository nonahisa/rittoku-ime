# Rittoku IME（六徳）

小説を書く人のための日本語入力システム（IME）です。Windows で動きます。

> **ベータ版です。** 入れたり外したりする前に、大事な文章は保存しておいてください。気づいたことは Issues へお寄せください。

[setsuna-ime](https://github.com/esehehelp/setsuna-ime)（MIT）を元にしています。元の setsuna-ime と共通と思われる不具合は [docs/既知の不具合.md](docs/既知の不具合.md) にまとめています。

## 動く環境

- Windows 11（64 ビット）で確かめています
- 入れるときはネットへつないでおきます。変換のモデルと辞書（約 270MB）を取ってくるためです

## 入れ方

1. [Releases](../../releases) から `Rittoku-IME-Setup-<版>.exe` を取ります
2. 取ったファイルを開きます
3. 「Windows によって PC が保護されました」と出たら、「詳細情報」を押してから「実行」を押します（インストーラーにコード署名をしていないため、この窓が出ます）
4. 「ユーザー アカウント制御」で［はい］を押します
5. ［インストール］を押します。モデルと辞書を取るので、数分かかります
6. ［完了］を押し、初めて入れたときは Windows を再起動します
7. タスクバーの右下の入力の印（「あ」や「A」）を押し、「Rittoku IME」を選びます

設定はスタート → すべてのアプリ → Rittoku IME → 「Rittoku IME 設定」で開きます。

## 外し方

スタート → 設定 → アプリ → インストールされているアプリ → 「Rittoku IME」の「…」→「アンインストール」

覚えた語と設定は、外しても `%APPDATA%\rittoku-ime` と `%LOCALAPPDATA%\rittoku-ime` に残ります。要らなければ、このフォルダーを消してください。

前の版から入れ替えたときは、1つ前の版へ戻せます。スタート → すべてのアプリ → Rittoku IME → 「前の版へ戻す」を押してください。

## 使っているもの

| もの | 使い道 | 許諾 |
|---|---|---|
| setsuna-ime 0.3.1 | 画面の側（TSF）・設定のアプリ・エンジンの土台 | MIT |
| Diphylleia-v1.0-flash | 変換のモデル（入れるときに取る） | Apache-2.0 |
| Nandina-v1.0-tiny | 読みの直し役（入れるときに取る） | Apache-2.0 |
| setsuna-ime-dict | 読みの辞書・解析器（入れるときに取る） | CC BY-SA 4.0 |
| ONNX Runtime | モデルを動かす部品 | MIT |
| 英日混在のモデルのデータ | 英字の混ざった入力 | ODC-By 1.0 |
| JMdict（EDRDG） | カタカナ英語の表のもと | CC BY-SA 4.0 |
| 常用漢字表 | 新字と旧字の組のもと | 告示（著作権の目的とならない） |

それぞれの許諾の全文と出どころは [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) にあります。設定のアプリの「この IME について」からも開けます。

## ソースから組む

- `engine/`：変換のエンジン
- `frontend/`：画面の側・設定のアプリ・シム（元の setsuna-ime のソースに手を入れたもの）
- `installer/`：組む台本とインストーラー
- `data/`：同音語の組・方言・ジャンル用語・カタカナ英語の表とその作り方

Rust（stable）と Inno Setup 6 を入れてから、次のように組みます。

```powershell
powershell -ExecutionPolicy Bypass -File installer\組む.ps1
powershell -ExecutionPolicy Bypass -File installer\出す.ps1 -Ort <onnxruntime.dll> -Mixed <mixed のフォルダー>
```

`-Ort` と `-Mixed` には、元の setsuna-ime 0.2.1 の配布に入っている `onnxruntime.dll` と `mixed` のフォルダーを渡します。

## 許諾

Rittoku IME のソースは [MIT](LICENSE) です。上の表のものはそれぞれの許諾のままで使います。
