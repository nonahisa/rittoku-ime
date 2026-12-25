# Third-party notices（使っているものの許諾）

Rittoku IME は、元の setsuna-ime（MIT）を土台にしています。このファイルには、Rittoku IME のインストーラーが入れるもの・取ってくるものの許諾をまとめます。
Rittoku IME のソースそのものの許諾は [LICENSE](LICENSE)（MIT）です。下に並ぶものは、それぞれの許諾のままで、MIT に替わりません。

## 一覧

| もの | 入り方 | 許諾 |
|---|---|---|
| setsuna-ime（画面の側・設定のアプリ・シムの元。エンジンの土台の crate） | Rittoku IME の部品に組み込み | MIT（Copyright (c) 2026 esehehelp。全文は下） |
| karukan-tsf・Mozc・Mozkey（ローマ字表の一式を含む）・azooKey・Unicode CLDR・vibrato ほか（setsuna-ime が使っているもの） | setsuna-ime と同じ | 元の setsuna-ime の THIRD_PARTY_NOTICES のとおり（下に写した） |
| 英日混在のモデルのデータ（mixed） | インストーラーに同梱 | Open Data Commons Attribution License（ODC-By）v1.0（下の Mixed input model data） |
| カタカナ英語の表（JMdict から作ったもの） | インストーラーに同梱（data\カタカナ英語.json） | CC BY-SA 4.0。JMdict（Electronic Dictionary Research and Development Group、http://www.edrdg.org/）から作った。この表はこのファイルと同じ CC BY-SA 4.0 で使えます |
| 新字と旧字の組 | エンジンに組み込み | 常用漢字表（平成22年内閣告示第2号）から作った。告示は著作権の目的とならない |
| 字の音訓と学年の表 | エンジンに組み込み | 常用漢字表（平成22年内閣告示第2号）の字・旧字・音・訓と、学年別漢字配当表（小学校学習指導要領 平成29年告示）の学年から作った。告示は著作権の目的とならない |
| 同音語の組・方言・ジャンル用語の表 | インストーラーに同梱（data） | Rittoku IME のもの（MIT） |
| Diphylleia-v1.1-flash（変換のモデル） | 入れるときに Hugging Face（esehe/Diphylleia-v1.1-flash）から取る。同梱しない | Apache-2.0 |
| Nandina-v1.0-tiny（読みの直し役） | 入れるときに Hugging Face（esehe/Nandina-v1.0-tiny）から取る。同梱しない | Apache-2.0 |
| setsuna-ime-dict（読みの辞書・解析器） | 入れるときに Hugging Face（esehe/setsuna-ime-dict）から取る。同梱しない | CC BY-SA 4.0（出典：SudachiDict・Mozc・UniDic・JMdict／JMnedict。Mozc を通して入っている IPAdic の表記は、下の IPAdic） |
| zenz（並べ替えのモデル） | 配らない（作者の文章で学習させた物は、作者の PC だけで使う） | — |
| Inno Setup（インストーラーを作る道具） | インストーラーの作りに使う | Inno Setup License |

## setsuna-ime

```
MIT License

Copyright (c) 2026 esehehelp

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## 元の setsuna-ime の THIRD_PARTY_NOTICES（写し）

元の setsuna-ime の main `9da8cca`（2026-12-22。0.4.0 とそのあとの2件）の THIRD_PARTY_NOTICES.md の写し（見出しの深さだけ替えた。11365a6 からの違いは、vibrato-packed の置き場が vendor/ から crates/ へ移ったのと、Android の Material Icons の節）。

## karukan-tsf

Parts of `crates/tsf` (the DLL exports, COM / TSF registration, the class
factory, the text input processor, edit sessions, the composition sink and
the display attributes) are adapted from karukan-tsf, part of
<https://github.com/anosatsuk124/karukan> (`karukan-tsf/`), which is dual
licensed under MIT or Apache-2.0. It is used here under the MIT License:

```
MIT License

Copyright (c) togatoga
Copyright (c) Satsuki Akiba <anosatsuk124@gmail.com>

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

### Mozc and Mozkey

Parts of Setsuna follow the design, rules and data of Mozc
(<https://github.com/google/mozc>) and of Mozkey, a Mozc fork
(<https://github.com/koyasi777/mozkey>), both under the BSD 3-Clause
License: the context privacy rules (`crates/ime-core/src/privacy.rs`, from
Mozkey's `src/session/zenz_text_privacy_analyzer.cc`), the private input
scopes (`crates/tsf`, as Mozc's `win32/tip`), Ctrl+Delete on a candidate
(Mozc's DeleteSelectedCandidate and suppression dictionary) and the user
dictionary's text format and parts of speech (`crates/ime-core/src/user_dict.rs`).
`crates/ime-core/data/emoji.tsv` is Mozc's emoji and emoticon data
(`src/data/emoji/emoji_data.tsv`, `src/data/emoticon/emoticon.tsv`), its
hiragana readings only. Part of the names of `crates/ime-core/data/names.tsv`
(those spelled with the letters typed) are Mozkey's English spelling presets
(`src/config/english_preset_catalog.inc`).

```
Copyright 2010-2018, Google Inc.
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

  * Redistributions of source code must retain the above copyright
    notice, this list of conditions and the following disclaimer.
  * Redistributions in binary form must reproduce the above
    copyright notice, this list of conditions and the following disclaimer
    in the documentation and/or other materials provided with the
    distribution.
  * Neither the name of Google Inc. nor the names of its
    contributors may be used to endorse or promote products derived from
    this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

### azooKey

`crates/ime-core/data/romaji/azik.tsv` is the AZIK table (the extended romaji
scheme by Kiyoshi Kimura) of azooKey's AzooKeyKanaKanjiConverter
(<https://github.com/azooKey/AzooKeyKanaKanjiConverter>,
`InputManagement/InputTables/defaultAzik.swift`), under the MIT License:

```
MIT License



Copyright (c) 2023 Miwa / Ensan



Permission is hereby granted, free of charge, to any person obtaining a copy

of this software and associated documentation files (the "Software"), to deal

in the Software without restriction, including without limitation the rights

to use, copy, modify, merge, publish, distribute, sublicense, and/or sell

copies of the Software, and to permit persons to whom the Software is

furnished to do so, subject to the following conditions:



The above copyright notice and this permission notice shall be included in all

copies or substantial portions of the Software.



THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR

IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,

FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE

AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER

LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,

OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE

SOFTWARE.
```

### Romaji table presets of Mozkey

`crates/ime-core/data/romaji/simplified_azik.tsv`, `shingetsu.tsv`, `seoto.tsv`
and `seoto_plus.tsv` are the romaji table presets Mozkey carries
(<https://github.com/koyasi777/mozkey>, `src/gui/config_dialog/roman_table_presets`,
v1.2.0), unchanged.

Simplified-AZIK (`simplified_azik.tsv`), under the MIT License:

```
MIT License

Copyright (c) 2022 tawara

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

新月配列 / Shingetsu (`shingetsu.tsv`), under the MIT License:

```
MIT License

Copyright (c) 2026 nagamine-git

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

せおと配列 / Seoto and Seoto Plus (`seoto.tsv`, `seoto_plus.tsv`), under the MIT
License, with the BSD 3-Clause notice of Google Inc. above (Mozc):

```
MIT License

Copyright (c) 2026 koyasi777

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

### Unicode CLDR

Part of the emoji readings in `crates/ime-core/data/emoji.tsv` come, through
Mozc's emoji data, from the Unicode Common Locale Data Repository
(<https://cldr.unicode.org/>):

```
UNICODE LICENSE V3

COPYRIGHT AND PERMISSION NOTICE

Copyright © 1991-2026 Unicode, Inc.

NOTICE TO USER: Carefully read the following legal agreement. BY
DOWNLOADING, INSTALLING, COPYING OR OTHERWISE USING DATA FILES, AND/OR
SOFTWARE, YOU UNEQUIVOCALLY ACCEPT, AND AGREE TO BE BOUND BY, ALL OF THE
TERMS AND CONDITIONS OF THIS AGREEMENT. IF YOU DO NOT AGREE, DO NOT
DOWNLOAD, INSTALL, COPY, DISTRIBUTE OR USE THE DATA FILES OR SOFTWARE.

Permission is hereby granted, free of charge, to any person obtaining a
copy of data files and any associated documentation (the "Data Files") or
software and any associated documentation (the "Software") to deal in the
Data Files or Software without restriction, including without limitation
the rights to use, copy, modify, merge, publish, distribute, and/or sell
copies of the Data Files or Software, and to permit persons to whom the
Data Files or Software are furnished to do so, provided that either (a)
this copyright and permission notice appear with all copies of the Data
Files or Software, or (b) this copyright and permission notice appear in
associated Documentation.

THE DATA FILES AND SOFTWARE ARE PROVIDED "AS IS", WITHOUT WARRANTY OF ANY
KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT OF
THIRD PARTY RIGHTS.

IN NO EVENT SHALL THE COPYRIGHT HOLDER OR HOLDERS INCLUDED IN THIS NOTICE
BE LIABLE FOR ANY CLAIM, OR ANY SPECIAL INDIRECT OR CONSEQUENTIAL DAMAGES,
OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS,
WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION,
ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THE DATA
FILES OR SOFTWARE.

Except as contained in this notice, the name of a copyright holder shall
not be used in advertising or otherwise to promote the sale, use or other
dealings in these Data Files or Software without prior written
authorization of the copyright holder.
```

### vibrato

`crates/vibrato-packed` is vibrato 0.5.3 (<https://github.com/daac-tools/vibrato>),
dual licensed under MIT or Apache-2.0, with changes listed in
`crates/vibrato-packed/VENDORED.md`. Its license texts are
`crates/vibrato-packed/LICENSE-MIT` (Copyright (c) 2022 legalforce-research)
and `crates/vibrato-packed/LICENSE-APACHE`.

### Material Icons

The Android app's toolbar and key vector icons
(`crates/android/app/src/main/res/drawable/ic_*.xml`) use Google Material Icons
(<https://fonts.google.com/icons>), licensed under the Apache License, Version
2.0 (see `crates/vibrato-packed/LICENSE-APACHE`).

### ChatGPT logo

The settings GUI's "Continue with ChatGPT" button carries OpenAI's ChatGPT
logo as OpenAI provides it for Sign in with ChatGPT buttons
(<https://developers.openai.com/siwc/website>). ChatGPT and its logo are
trademarks of OpenAI; they are used only to mark that button.

### Mixed input model data

`crates/ime-core/data/mixed` (kana n-gram and Latin word counts, no text) is
derived from:

- FineWeb2-edu-japanese, <https://huggingface.co/datasets/hotchpotch/fineweb-2-edu-japanese>,
  derived from FineWeb-2, <https://huggingface.co/datasets/HuggingFaceFW/fineweb-2>:
  Open Data Commons Attribution License (ODC-By) v1.0; its use is also
  subject to the Common Crawl Terms of Use, <https://commoncrawl.org/terms-of-use>.
- FineWeb, <https://huggingface.co/datasets/HuggingFaceFW/fineweb> (`sample/10BT`):
  ODC-By v1.0; Common Crawl Terms of Use.
- The readings were made with Sudachi and SudachiDict
  (<https://github.com/WorksApplications/SudachiDict>, Apache-2.0).

The counts are distributed under ODC-By v1.0,
<https://opendatacommons.org/licenses/by/1-0/>.

## IPAdic（mecab-ipadic）

Rittoku IME が入れるときに取ってくる読みの辞書（setsuna-ime-dict）には、Mozc の辞書を通して、IPAdic（mecab-ipadic）から来た部分が入っています。IPAdic の許諾の文を、元のまま載せます。

```
Copyright 2000, 2001, 2002, 2003 Nara Institute of Science
and Technology.  All Rights Reserved.

Use, reproduction, and distribution of this software is permitted.
Any copy of this software, whether in its original form or modified,
must include both the above copyright notice and the following
paragraphs.

Nara Institute of Science and Technology (NAIST),
the copyright holders, disclaims all warranties with regard to this
software, including all implied warranties of merchantability and
fitness, in no event shall NAIST be liable for
any special, indirect or consequential damages or any damages
whatsoever resulting from loss of use, data or profits, whether in an
action of contract, negligence or other tortuous action, arising out
of or in connection with the use or performance of this software.

A large portion of the dictionary entries
originate from ICOT Free Software.  The following conditions for ICOT
Free Software applies to the current dictionary as well.

Each User may also freely distribute the Program, whether in its
original form or modified, to any third party or parties, PROVIDED
that the provisions of Section 3 ("NO WARRANTY") will ALWAYS appear
on, or be attached to, the Program, which is distributed substantially
in the same form as set out herein and that such intended
distribution, if actually made, will neither violate or otherwise
contravene any of the laws and regulations of the countries having
jurisdiction over the User or the intended distribution itself.

NO WARRANTY

The program was produced on an experimental basis in the course of the
research and development conducted during the project and is provided
to users as so produced on an experimental basis.  Accordingly, the
program is provided without any warranty whatsoever, whether express,
implied, statutory or otherwise.  The term "warranty" used herein
includes, but is not limited to, any warranty of the quality,
performance, merchantability and fitness for a particular purpose of
the program and the nonexistence of any infringement or violation of
any right of any third party.

Each user of the program will agree and understand, and be deemed to
have agreed and understood, that there is no warranty whatsoever for
the program and, accordingly, the entire risk arising from or
otherwise connected with the program is assumed by the user.

Therefore, neither ICOT, the copyright holder, or any other
organization that participated in or was otherwise related to the
development of the program and their respective officials, directors,
officers and other employees shall be held liable for any and all
damages, including, without limitation, general, special, incidental
and consequential damages, arising out of or otherwise in connection
with the use or inability to use the program or any product, material
or result produced or otherwise obtained by using the program,
regardless of whether they have been advised of, or otherwise had
knowledge of, the possibility of such damages at any time during the
project or thereafter.  Each user will be deemed to have agreed to the
foregoing by his or her commencement of use of the program.  The term
"use" as used herein includes, but is not limited to, the use,
modification, copying and distribution of the program and the
production of secondary products from the program.

In the case where the program, whether in its original form or
modified, was distributed or delivered to or received by a user from
any person, organization or entity other than ICOT, unless it makes or
grants independently of ICOT any specific warranty to the user in
writing, such person, organization or entity, will also be exempted
from and not be held liable to the user for any such damages as noted
above as far as the program is concerned.
```
