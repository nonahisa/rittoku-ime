; Rittoku IME のインストーラー（Inno Setup 6。全製品共通の更新の決まりに合わせる）
; 組み方：出す.ps1 が中身（部品・台本・mixed）を一つのフォルダーに集め、ISCC へ /DRVer=<版> /DPayload=<そのフォルダー> を渡す。
; 版の名前は RVer（ISPP の名前は大文字と小文字を分けないので、Ver にすると ISPP の VER を上書きして組めない）。
;
; 作り：
;   - 0.7.0 から：管理者として開く（［はい］は開くときの1回）。
;     部品・モデル・core.txt・前の版・installed.toml は %ProgramFiles%\rittoku-ime（管理者だけが書ける。元の setsuna-ime の install.ps1 と同じ）。
;     作者の学習・設定・控え・作品の知らせは %LOCALAPPDATA%\rittoku-ime・%APPDATA%\rittoku-ime のまま。前の置き場の部品とモデルは消さず、前の版として戻せる。
;     利用者ごとに入れた前の版の「アプリと機能」の行（HKCU）は消す（二つ並ばないように）
;   - 中身はいったん %ProgramFiles%\rittoku-ime\入れる途中\<版> に置き、
;     入れ替え.ps1 が控えを取ってから部品を入れ替える（動いている DLL も、名前を変えて脇へよける）
;   - IME の登録（regsvr32）が要るのは初めて入れるときだけ。そのときだけ管理者の確認を出す
;   - モデルと辞書（初めては約55MB）はインストーラーに入れない。部品を取る.ps1 が版を固めた一覧から取り、SHA-256 を照らす。もうあれば取らない。
;     部品より先に取り、取れなければ部品を替えない（0.5.0 から、版ごとにモデルが替わる）
;   - 「アプリと機能」から外せる。外すときは登録を外し（管理者の確認）、部品と取ったモデルを消す。学習・設定・控えは残す
;   - スタートメニューに「前の版へ戻す」を置く
;   - 試し：/RITTOKUTRIAL=<置き場> を付けると、<置き場>\root・<置き場>\roaming へ入れる（下の [Code] の頭）
#ifndef RVer
  #define RVer "0.0.0"
#endif
#ifndef RFileVer
  #define RFileVer RVer
#endif
#ifndef Payload
  #define Payload "中身"
#endif

[Setup]
AppId={{6B0B3C52-7F2E-4C21-9C2E-5E3D7A1F0B61}
; インストーラーは同時に1つだけ
SetupMutex=RittokuIMESetup,Global\RittokuIMESetup
AppName=Rittoku IME
AppVersion={#RVer}
AppVerName=Rittoku IME {#RVer}
AppPublisher=Rittoku IME
; Windows のファイルの版は数字だけ（0.8.0-beta.1 は 0.8.0.1。出す.ps1 が RFileVer を渡す）
VersionInfoVersion={#RFileVer}
PrivilegesRequired=admin
; 試し（/RITTOKUTRIAL）では /CURRENTUSER を付けて管理者なしで動かす
PrivilegesRequiredOverridesAllowed=commandline
; 64 ビットで動かす（{sys} を 64 ビットの System32 に、HKCR を 64 ビットの登録の見え方にする。IME の DLL は 64 ビット）
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
DefaultDirName={code:MachineDir}\入れる途中\{#RVer}
DisableDirPage=yes
DisableProgramGroupPage=yes
UsePreviousAppDir=no
UninstallFilesDir={code:MachineDir}\更新\外し役
Uninstallable=not IsTrial
CreateUninstallRegKey=not IsTrial
UninstallDisplayName=Rittoku IME
UninstallDisplayIcon={commonpf64}\rittoku-ime\rittoku-ime-settings.exe
; インストーラーの印（作者が選んだ「あ」の札。正は 試作\アイコン。設定のアプリの exe にも同じ印が入り、「アプリと機能」とスタートメニューはそれを使う）
SetupIconFile={#SourcePath}..\アイコン\rittoku-ime.ico
OutputBaseFilename=Rittoku-IME-Setup-{#RVer}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=no
RestartApplications=no

[Languages]
Name: "ja"; MessagesFile: "compiler:Languages\Japanese.isl"

[Files]
Source: "{#Payload}\*"; DestDir: "{app}"; Flags: recursesubdirs ignoreversion
; 言語の一覧（Win＋Space）の印。下の 3c が部品の置き場へ写す（部品ではないので、前の版へ戻しても残る）
Source: "{#SourcePath}..\アイコン\rittoku-ime.ico"; DestDir: "{app}"; Flags: ignoreversion

[InstallDelete]
; 0.12.2 までの名前のショートカット。名前を替えたので、古いほうを消す
Type: files; Name: "{userprograms}\Rittoku IME\前の版へ戻す.lnk"; Check: not IsTrial

[Icons]
Name: "{userprograms}\Rittoku IME\Rittoku IME 設定"; Filename: "{commonpf64}\rittoku-ime\rittoku-ime-settings.exe"; Check: not IsTrial
; 前の版へ戻すは Program Files に書くので、管理者として開く（［はい］が出る）。
; -Command の中の " は \" と書く。0.12.3 までは " のままで、道の空白で切れ、何も出ずに終わっていた（点検）
Name: "{userprograms}\Rittoku IME\前のバージョンに戻す"; Filename: "{sys}\WindowsPowerShell\v1.0\powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy Bypass -Command ""Start-Process powershell.exe -Verb RunAs -ArgumentList '-NoProfile -ExecutionPolicy Bypass -File \""{commonpf64}\rittoku-ime\前の版へ戻す.ps1\""'"""; IconFilename: "{commonpf64}\rittoku-ime\rittoku-ime-settings.exe"; Check: not IsTrial

[Code]
var
  // 初めて入れるときだけ出す、既定の入力にするかの問い
  DefaultPage: TInputOptionWizardPage;
  // 入れ替えができなかった訳（空ならできた）。終わりの画面が「完了しました」と言わないように
  Failure: String;

// 試し：/RITTOKUTRIAL=<置き場> を付けて開くと、<置き場>\root と <置き場>\roaming へ入れる（台本に -Trial を付け、本物の置き場を断らせる）。
// IME の登録・スタートメニュー・「アプリと機能」への書き込みはしない。登録が要るかどうかは <置き場>\インストーラーの記録.txt に書く。
// モデルと辞書は <置き場>\一覧.json があればそれから、/RITTOKUBASEURL=<頭> があればそこから取る
function TrialDir: String;
begin
  Result := ExpandConstant('{param:RITTOKUTRIAL|}');
end;

function IsTrial: Boolean;
begin
  Result := TrialDir <> '';
end;

function RootDir(Param: String): String;
begin
  if IsTrial then
    Result := TrialDir + '\root'
  else
    Result := ExpandConstant('{localappdata}\rittoku-ime');
end;

// 部品・モデルの置き場（0.7.0 から Program Files。試しでは <置き場>\machine）
function MachineDir(Param: String): String;
begin
  if IsTrial then
    Result := TrialDir + '\machine'
  else
    Result := ExpandConstant('{commonpf64}\rittoku-ime');
end;

// 台本へ渡す置き場：-Root は部品の置き場、-UserRoot は作者の置き場
function TrialArgs: String;
begin
  if IsTrial then
    Result := ' -Root "' + MachineDir('') + '" -UserRoot "' + RootDir('') + '" -Roaming "' + TrialDir + '\roaming" -Trial'
  else
    Result := '';
end;

procedure TrialNote(const Line: String);
begin
  if IsTrial then
    SaveStringToFile(TrialDir + '\インストーラーの記録.txt', Line + #13#10, True);
end;

function RunPs(const Script, Args: String; Show: Integer): Integer;
var
  Code: Integer;
begin
  if not Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'), '-NoProfile -ExecutionPolicy Bypass -File "' + Script + '" ' + Args, '', Show, ewWaitUntilTerminated, Code) then
    Code := -1;
  Result := Code;
end;

function RunElevated(const Exe, Args: String): Boolean;
var
  Code: Integer;
begin
  // Code は起こせなかったときの理由（起こしたものの終わりの値ではない）
  Result := ShellExec('runas', Exe, Args, '', SW_HIDE, ewWaitUntilTerminated, Code);
end;

// 登録したシムを通して、core.txt の本体が起きるか。出力は 本体の確かめ.txt に残す（共通.ps1 の Test-CoreComesUp と同じ名前）。
// PC が混んでいると良い本体も落ちることがあるので、落ちたら少し待ってもう1回だけ確かめる（入れ直し）
function CoreComesUp(const Root: String): Boolean;
var
  Name: AnsiString;
  N, Code: Integer;
  Log: String;
begin
  Result := False;
  if not LoadStringFromFile(Root + '\core.txt', Name) or (Trim(Name) = '') then
    Exit;
  Log := '\本体の確かめ.txt';
  for N := 1 to 2 do begin
    if Exec(ExpandConstant('{cmd}'), '/d /s /c ""' + Root + '\setsuna-tsf-check.exe" "' + Trim(Name) + '" > "' + Root + Log + '" 2>&1"', Root, SW_HIDE, ewWaitUntilTerminated, Code) and (Code = 0) then begin
      Result := True;
      Exit;
    end;
    if N = 1 then begin
      CopyFile(Root + Log, Root + '\本体の確かめ_1回目.txt', False);
      Sleep(3000);
    end;
  end;
end;

// IME の登録が指している DLL（無ければ空）
function RegisteredDll: String;
begin
  if not RegQueryStringValue(HKCR, 'CLSID\{C3F4DFA2-6E28-4AA0-9DAA-407B575EF52D}\InprocServer32', '', Result) then
    Result := '';
end;

// 入力の一覧の台本へ渡す試しの引数（-Roaming は取らない）
function TrialArgsForList: String;
begin
  Result := ' -Root "' + RootDir('') + '" -Trial';
end;

// 入力の一覧に足した印（初めの1回だけ足すため。控えの下なので部品として扱われない）
function ListMark: String;
begin
  Result := RootDir('') + '\控え\入力の一覧に足した.txt';
end;

// フロントエンドの学習を振り分けた印（初めの1回だけ）
function SplitMark: String;
begin
  Result := ExpandConstant('{localappdata}\rittoku-ime\控え\学習を振り分けた.txt');
end;

// IME のプロファイル（言語の一覧の名前と印。tsf-reg の IME の CLSID と profile。TSF がプロファイルを置く鍵の形は実機で確かめる）
function ProfileKey: String;
begin
  Result := 'SOFTWARE\Microsoft\CTF\TIP\{C3F4DFA2-6E28-4AA0-9DAA-407B575EF52D}\LanguageProfile\0x00000411\{ACEB29C0-964E-4FF1-8BDC-B507AAB78873}';
end;

// 入力の一覧にまだ足していない（初めて入れる・外したあとに入れ直す）。前から使っている人には訊かず、既定にも触れない
function AskDefault: Boolean;
begin
  Result := not FileExists(ListMark);
end;

// ［既定にする］を選んだか。画面を出さずに入れたときは訊いていないので、いつも空
function DefaultArg: String;
begin
  if not WizardSilent and AskDefault and (DefaultPage.SelectedValueIndex = 0) then
    Result := ' -Default'
  else
    Result := '';
end;

procedure InitializeWizard;
begin
  DefaultPage := CreateInputOptionPage(wpWelcome, '既定の入力', 'Rittoku IME を既定の入力にしますか？',
    '既定にすると、Windows の再起動後も Rittoku IME で始まります。あとから Windows の「設定」で変更できます。', True, False);
  DefaultPage.Add('既定にする');
  DefaultPage.Add('既定にしない（使うときに、Windows キーと Space で切り替える）');
  DefaultPage.SelectedValueIndex := 0;
end;

function ShouldSkipPage(PageID: Integer): Boolean;
begin
  Result := (PageID = DefaultPage.ID) and not AskDefault;
end;

// 「アプリと機能」のバージョンを、いま入っている部品のものに直す（Inno Setup は、部品を入れ替える前に新しい番号を書いている）。
// 部品が無い（初めて入れるのに失敗した）ときは、合わせる番号が無いので触れない
procedure ShowInstalledVersion;
var
  Raw: AnsiString;
  Ver, Key: String;
  I: Integer;
begin
  if not LoadStringFromFile(MachineDir('') + '\版.txt', Raw) then Exit;
  Ver := '';
  // 数字・点・- と英字だけを取る（頭の BOM と終わりの改行を落とす）
  for I := 1 to Length(Raw) do
    if ((Raw[I] >= '0') and (Raw[I] <= '9')) or (Raw[I] = '.') or (Raw[I] = '-') or ((Raw[I] >= 'a') and (Raw[I] <= 'z')) then
      Ver := Ver + Raw[I];
  if (Ver = '') or (Ver = '{#RVer}') then Exit;
  Key := 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{6B0B3C52-7F2E-4C21-9C2E-5E3D7A1F0B61}_is1';
  if IsTrial then
    TrialNote('「アプリと機能」のバージョン：' + Ver + '（試しなので書かない）')
  else if RegValueExists(HKLM64, Key, 'DisplayVersion') then
    RegWriteStringValue(HKLM64, Key, 'DisplayVersion', Ver);
end;

// できなかったことを伝え、終わりの画面と終わりの値にも残す。
// 窓は SuppressibleMsgBox で出す（MsgBox は /SUPPRESSMSGBOXES を付けても出て、押すまで止まる）
procedure Fail(const Text: String);
begin
  Failure := Text;
  ShowInstalledVersion;
  SuppressibleMsgBox(Text, mbError, MB_OK, IDOK);
end;

// 前の回が途中で落ちたままか（入れ替え.ps1 の Save-State の印が残っている）。そのときは「前のまま動きます」と言わない
function StillText: String;
var
  F: TFindRec;
  D: String;
begin
  // 初めて入れるときは、前のバージョンが無い
  if FileExists(MachineDir('') + '\版.txt') or FileExists(RootDir('') + '\版.txt') then Result := '現在のバージョンを引き続き使用できます。' else Result := '';
  D := MachineDir('') + '\入れる途中\';
  if FindFirst(D + '始める前-*', F) then
    try
      repeat
        if FileExists(D + F.Name + '\そろった.txt') then
          Result := '前回のインストールが中断されたままです。学習と単語は変更されていません。';
      until not FindNext(F);
    finally
      FindClose(F);
    end;
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  if (CurPageID = wpFinished) and (Failure <> '') then begin
    WizardForm.FinishedHeadingLabel.Caption := 'Rittoku IME をインストールできませんでした';
    WizardForm.FinishedLabel.Caption := Failure;
  end;
end;

function GetCustomSetupExitCode: Integer;
begin
  if Failure <> '' then Result := 20 else Result := 0;
end;

// <Dir> の下の、名前が数字で始まるフォルダーのうち <Keep> でないものを消す（消せなかった数と名前は試しの記録へ。止めない）
procedure RemoveOldStaging(const Dir, Keep: String);
var
  F: TFindRec;
  Removed, Failed: Integer;
begin
  Removed := 0;
  Failed := 0;
  if FindFirst(Dir + '\*', F) then begin
    try
      repeat
        if ((F.Attributes and FILE_ATTRIBUTE_DIRECTORY) <> 0) and (F.Name <> '.') and (F.Name <> '..')
           and (CompareText(F.Name, Keep) <> 0) and (Length(F.Name) > 0) and (F.Name[1] >= '0') and (F.Name[1] <= '9') then begin
          if DelTree(Dir + '\' + F.Name, True, True, True) then
            Removed := Removed + 1
          else begin
            Failed := Failed + 1;
            TrialNote('途中の置き場を消せなかった：' + F.Name);
          end;
        end;
      until not FindNext(F);
    finally
      FindClose(F);
    end;
  end;
  TrialNote('途中の置き場の古い版を消した：' + IntToStr(Removed) + '・消せなかった：' + IntToStr(Failed));
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Root, Dll, Args, Icon, Cur: String;
  Code, Show: Integer;
begin
  if CurStep <> ssPostInstall then Exit;
  // 部品の置き場（0.7.0 から Program Files）。台本・エンジン・シムはここ
  Root := MachineDir('');
  // 0.6.0 から、登録するのはシム（開いているアプリにも更新が効く）。シムが無い版は本体の DLL
  if FileExists(ExpandConstant('{app}\rittoku_ime_tsf_shim.dll')) then
    Dll := Root + '\rittoku_ime_tsf_shim.dll'
  else
    Dll := Root + '\rittoku_ime_tsf.dll';
  // 1. モデルと辞書を先に取る（版ごとにモデルが替わる。0.5.0 から v1.2。もうあれば取らない）。取れなければ部品を替えずに止める
  //    （移したエンジンは前のモデルを読めず、前のエンジンは新しいモデルを読めないので、そろってから部品と設定を替える）
  // 部品を取る.ps1 は -UserRoot を取らない。前の置き場のモデルは -CopyFrom（同じ SHA-256 なら取らずに写す）
  if IsTrial then
    Args := ' -Root "' + Root + '" -Roaming "' + TrialDir + '\roaming" -Trial -CopyFrom "' + RootDir('') + '\models"'
  else
    Args := '';
  if IsTrial and FileExists(TrialDir + '\一覧.json') then
    Args := Args + ' -List "' + TrialDir + '\一覧.json"';
  if ExpandConstant('{param:RITTOKUBASEURL|}') <> '' then
    Args := Args + ' -BaseUrl "' + ExpandConstant('{param:RITTOKUBASEURL|}') + '"';
  // 進み具合を見せる（試しでは窓を出さない）
  if IsTrial then Show := SW_HIDE else Show := SW_SHOWNORMAL;
  Code := RunPs(ExpandConstant('{app}\部品を取る.ps1'), Args, Show);
  TrialNote('モデルと辞書：' + IntToStr(Code));
  if Code = 3 then begin
    Fail('Microsoft Store 版のアプリから起動されたため、インストールできませんでした。エクスプローラーからインストーラーを開いてください。');
    Exit;
  end;
  if Code <> 0 then begin
    Fail('変換モデルと辞書をダウンロードできませんでした。' + StillText + 'インターネット接続を確認してから、インストーラーをもう一度開いてください。');
    Exit;
  end;
  // 2. 部品と設定のモデルの道を入れ替える
  Code := RunPs(ExpandConstant('{app}\入れ替え.ps1'), '-From "' + ExpandConstant('{app}') + '" -Version "{#RVer}"' + TrialArgs, SW_HIDE);
  TrialNote('入れ替え：' + IntToStr(Code));
  if Code = 3 then begin
    Fail('Microsoft Store 版のアプリから起動されたため、インストールできませんでした。エクスプローラーからインストーラーを開いてください。');
    Exit;
  end;
  // 5：部品を替えたあとで止まった。前のままではないので、そう言わない
  if Code = 5 then begin
    Fail('インストールが中断されました。学習と単語は変更されていません。ほかのアプリを閉じてから、もう一度インストールしてください。');
    Exit;
  end;
  // 4：新しい本体が起きなかったので、全部を始める前へ戻した（前は部品だけ新しいまま終わっていた）
  if Code = 4 then begin
    Fail('新しいバージョンで文字を入力できることを確認できませんでした。前のバージョンに戻したため、引き続き使用できます。');
    Exit;
  end;
  if Code = 6 then begin
    Fail('別のインストール、または「前のバージョンに戻す」を実行中です。終了してから、インストーラーをもう一度開いてください。');
    Exit;
  end;
  if (Code <> 0) and (Code <> 2) then begin
    Fail('ファイルを更新できませんでした（' + IntToStr(Code) + '）。' + StillText);
    Exit;
  end;
  // バックアップに写せなかった物があれば伝える（入れ替え.ps1 が書く。無ければ何も言わない）
  if FileExists(RootDir('') + '\控え\写せなかった物.txt') then begin
    TrialNote('バックアップに写せなかった物がある');
    SuppressibleMsgBox('学習や設定のうち、使用中のためバックアップできなかったファイルがあります（元のファイルは変更されていません）。一覧：' + RootDir('') + '\控え\写せなかった物.txt', mbInformation, MB_OK, IDOK);
  end;
  // 3. IME の登録（初めて入れるとき、または登録が別の DLL を指しているときだけ）
  if (Code = 2) and IsTrial then
    TrialNote('登録が要る（試しなので登録しない）')
  else if Code = 2 then begin
    // インストーラーはもう管理者として動いているので、ここで確認は出ない
    // regsvr32 が起きただけでは、登録できたとは言えない。登録が指す DLL を読み直して見る
    if not RunElevated(ExpandConstant('{sys}\regsvr32.exe'), '/s "' + Dll + '"') or (CompareText(RegisteredDll, Dll) <> 0) then
      Fail('IME を登録できませんでした。インストーラーをもう一度開くと、登録を再試行します。')
    else if ExtractFileName(Dll) = 'rittoku_ime_tsf_shim.dll' then begin
      // 登録したシムを通して、core.txt の本体が起きるかを確かめる。起きなければ、本体の DLL を直に登録する形へ戻す
      if not CoreComesUp(Root) then begin
        SuppressibleMsgBox('新しい登録方式（シム）で IME を起動できませんでした。以前の登録方式（本体の DLL を直接登録）に変更します。', mbError, MB_OK, IDOK);
        RunElevated(ExpandConstant('{sys}\regsvr32.exe'), '/s "' + Root + '\rittoku_ime_tsf.dll"');
        if CompareText(RegisteredDll, Root + '\rittoku_ime_tsf.dll') <> 0 then
          Fail('IME を登録できませんでした。インストーラーをもう一度開くと、登録を再試行します。');
      end;
    end;
  end;
  // 3c. 言語の一覧（Win＋Space）の印。シムの登録（regsvr32 → RegisterProfile）は印なしで書くので、
  //     登録のあとに、プロファイルの IconFile がこの印のファイルでなければ、IconFile と IconIndex の2つの値だけを書く
  //     （名前・有効・既定には触れない。windows-rs の ITfInputProcessorProfiles には印だけを書く口が無く、AddLanguageProfile・RegisterProfile は名前も書き直す）。
  //     プロファイルの鍵が無ければ書かない（鍵を新しく作らない）。インストーラーはもう管理者として動いているので、確認は出ない。
  //     書けなくても止めない（一覧の印が出ないだけ）。印のファイルは部品ではないので、前の版へ戻しても残り、外すと消える（外す.ps1）
  if IsTrial then
    TrialNote('言語の一覧の印：試しなので書かない')
  else if (RegisteredDll <> '') and RegValueExists(HKLM64, ProfileKey, 'Description') then begin
    Icon := Root + '\rittoku-ime.ico';
    if CopyFile(ExpandConstant('{app}\rittoku-ime.ico'), Icon, False) then begin
      if not RegQueryStringValue(HKLM64, ProfileKey, 'IconFile', Cur) then Cur := '';
      if CompareText(Cur, Icon) <> 0 then begin
        RegWriteStringValue(HKLM64, ProfileKey, 'IconFile', Icon);
        RegWriteDWordValue(HKLM64, ProfileKey, 'IconIndex', 0);
      end;
    end;
  end;
  // 3b. 利用者ごとに入れた前の版（0.6 まで）の「アプリと機能」の行を消す（管理者で入れた行と二つ並ばないように。前の版の部品は前の版として残る）
  if not IsTrial then
    RegDeleteKeyIncludingSubkeys(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{6B0B3C52-7F2E-4C21-9C2E-5E3D7A1F0B61}_is1');
  // 4. 入力の一覧に足し、［既定にする］を選んだときだけ既定にする（一覧は 既定の問いは）。
  //    画面を出さずに入れたとき（/SILENT）は訊いていないので、既定にはしない。
  //    初めの1回だけ（作者があとで一覧から外したら、更新のたびに戻さない）。前の一覧は <Root>\控え に書く。管理者は要らない
  if IsTrial then
    TrialNote('入力の一覧：' + IntToStr(RunPs(ExpandConstant('{app}\入力の一覧.ps1'), TrialArgsForList + DefaultArg, SW_HIDE)) + DefaultArg)
  else if (RegisteredDll <> '') and not FileExists(ListMark) then begin
    Code := RunPs(Root + '\入力の一覧.ps1', DefaultArg, SW_HIDE);
    if (Code = 0) or (Code = 2) then begin
      SaveStringToFile(ListMark,GetDateTimeString('yyyy-mm-dd hh:nn:ss', '-', ':') + #13#10, False);
      if Code = 2 then
        SuppressibleMsgBox('Rittoku IME を既定の入力にできませんでした。Windows の「設定」→「時刻と言語」→「入力」→「キーボードの詳細設定」で変更できます。', mbError, MB_OK, IDOK);
    end else
      SuppressibleMsgBox('Rittoku IME を入力方式の一覧に追加できませんでした（' + IntToStr(Code) + '）。Windows の「設定」→「時刻と言語」で追加できます。', mbError, MB_OK, IDOK);
  end;
  // 5. フロントエンドの共通の学習を、エンジンの学習と突き合わせて作品・アプリごとへ振り分ける（初めの1回だけ。
  //    エンジンが learning.jsonl.before-split-<時刻> の控えを置いてから書く。試しでは数えるだけ）
  if IsTrial then begin
    Exec(Root + '\rittoku-ime-core.exe', 'split-learning --dry', Root, SW_HIDE, ewWaitUntilTerminated, Code);
    TrialNote('学習の振り分け（数えるだけ）：' + IntToStr(Code));
  end else if not FileExists(SplitMark) then begin
    if Exec(Root + '\rittoku-ime-core.exe', 'split-learning', Root, SW_HIDE, ewWaitUntilTerminated, Code) and (Code = 0) and ForceDirectories(ExtractFileDir(SplitMark)) then
      SaveStringToFile(SplitMark, GetDateTimeString('yyyy-mm-dd hh:nn:ss', '-', ':') + #13#10, False);
  end;
  // 6. 前に入れた版の途中の置き場（入れる途中\<版>）を消す（
  //    前は消していなかったので、入れるたびに1つ（30〜44MB）残り、0.7.2〜0.9.0-beta.14 の17個がたまっていた）。
  //    ここへ来るのは入れ替えが通ったときだけ。いま入れた版（{app}）は残す（外し役の記録が指す）。
  //    消すのは名前が数字で始まる版のフォルダーだけ（前の版へ戻す.ps1 が使う「戻す前-…」「前の版-移す」には触れない）
  RemoveOldStaging(Root + '\入れる途中', ExtractFileName(ExpandConstant('{app}')));
end;

// 外すとき：先に IME の登録を外す。断られたり外せなかったりしたら、外すのをやめる（部品を消すと、登録が消えた道を指して残り、
// 同じ名前の DLL を置かれると、それが読み込まれてしまう）。RegisteredDll は上

function InitializeUninstall: Boolean;
var
  Root, Dll: String;
  Code: Integer;
begin
  Result := True;
  Root := ExpandConstant('{commonpf64}\rittoku-ime');
  Dll := RegisteredDll;
  // 登録がこの置き場の DLL を指していなければ、外す登録は無い
  if (Dll = '') or (Pos(Lowercase(Root + '\'), Lowercase(Dll)) <> 1) then Exit;
  if MsgBox('IME の登録を解除します。学習・設定・バックアップは削除されません。', mbConfirmation, MB_OKCANCEL) <> IDOK then begin
    Result := False;
    Exit;
  end;
  // 作者の入力の一覧から先に外す（登録を外したあとに一覧に残ると、一覧が無い IME を指す）。足したのがこのインストーラーのときだけ。
  // 前の一覧は <Root>\控え に書く。外せなくても登録は外す（一覧からは Windows の「設定」で外せる）
  if FileExists(ListMark) then begin
    Code := RunPs(Root + '\入力の一覧.ps1', '-Remove', SW_HIDE);
    // 一覧から外れていれば印は消す（残すと、入れ直しても一覧に足されない）。2：既定だけ残った
    if (Code = 0) or (Code = 2) then DeleteFile(ListMark);
    if Code = 2 then
      SuppressibleMsgBox('Rittoku IME が既定の入力方式に設定されたままです。Windows の「設定」→「時刻と言語」→「入力」→「キーボードの詳細設定」で変更してください。', mbError, MB_OK, IDOK)
    else if Code <> 0 then
      SuppressibleMsgBox('Rittoku IME を入力方式の一覧から削除できませんでした。Windows の「設定」→「時刻と言語」で削除してください。', mbError, MB_OK, IDOK);
  end;
  RunElevated(ExpandConstant('{sys}\regsvr32.exe'), '/u /s "' + Dll + '"');
  if RegisteredDll <> '' then begin
    SuppressibleMsgBox('IME の登録を解除できなかったため、アンインストールを中止しました（ファイルは削除されていません）。「アプリと機能」から、もう一度アンインストールしてください。', mbError, MB_OK, IDOK);
    Result := False;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Root: String;
begin
  if CurUninstallStep <> usUninstall then Exit;
  Root := ExpandConstant('{commonpf64}\rittoku-ime');
  if RunPs(Root + '\外す.ps1', '', SW_HIDE) <> 0 then
    SuppressibleMsgBox('一部のファイルを削除できませんでした。残ったファイルは ' + Root + ' にあります。学習・設定・バックアップは削除されていません。', mbError, MB_OK, IDOK);
end;