; ============================================================================
;  Runtoy 安装包脚本（Inno Setup 6）
;
;  这个文件由 scripts\build-installer.ps1 调用 ISCC.exe 编译，不要手动双击。
;  参数通过环境变量传入（环境变量比 /D 命令行参数省心，不用担心空格和引号）：
;
;      RUNTOY_APP_VERSION   版本号，例如 0.1.0
;      RUNTOY_STAGE_DIR     已铺好的源目录，绝对路径
;      RUNTOY_OUTPUT_DIR    产物输出目录，绝对路径
;      RUNTOY_APP_EXE       入口 exe 文件名，例如 runtoy-app.exe
;
;  产物：<RUNTOY_OUTPUT_DIR>\Runtoy-<版本>-x64-setup.exe
;
;  安装形态：逐用户安装（PrivilegesRequired=lowest），不弹 UAC，装到
;  %LOCALAPPDATA%\Programs\Runtoy，卸载走「应用和功能」。
;  选择这个形态 + 选择 Inno Setup 的理由见 docs/03-ci-and-release.md 第 9 节。
;
;  维护者：ci-release。
; ============================================================================

; ---- 参数 ------------------------------------------------------------------
#define AppVersion GetEnv('RUNTOY_APP_VERSION')
#define StageDir   GetEnv('RUNTOY_STAGE_DIR')
#define OutDir     GetEnv('RUNTOY_OUTPUT_DIR')
#define ExeName    GetEnv('RUNTOY_APP_EXE')

#if AppVersion == ""
  #error 环境变量 RUNTOY_APP_VERSION 没有设置，无法编译安装包。
#endif
#if StageDir == ""
  #error 环境变量 RUNTOY_STAGE_DIR 没有设置，无法编译安装包。
#endif
#if OutDir == ""
  #error 环境变量 RUNTOY_OUTPUT_DIR 没有设置，无法编译安装包。
#endif
#if ExeName == ""
  #error 环境变量 RUNTOY_APP_EXE 没有设置，无法编译安装包。
#endif

; 源目录里必须真的有那个 exe，否则 [Files] 会在编译期报错。这里提前给出更直白的提示。
#if !FileExists(AddBackslash(StageDir) + ExeName)
  #error StageDir 里找不到入口 exe。先跑 scripts\build-portable.ps1 把目录铺出来。
#endif

; ---- 固定信息 --------------------------------------------------------------
#define AppName        "Runtoy"
#define AppPublisher   "Runtoy contributors"
#define AppUrl         "https://github.com/TheZhuDaXian/runtoy"
; AppId 一旦发布就不能改，否则同机器上会出现"装了两个 Runtoy / 卸载删错了"。
#define AppIdGuid      "{{8F2A0C7E-4B3D-4E9A-9C61-2D5B7A1E4F03}"

[Setup]
AppId={#AppIdGuid}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppUrl}
AppSupportURL={#AppUrl}/issues
AppUpdatesURL={#AppUrl}/releases

; 逐用户安装：不弹 UAC，装到 %LOCALAPPDATA%\Programs\Runtoy。
; {autopf} 在 lowest 权限下自动解析成 {localappdata}\Programs。
PrivilegesRequired=lowest
DefaultDirName={autopf}\Runtoy
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
DisableDirPage=auto
AllowNoIcons=yes

; 只认 64 位 Windows。x64compatible 需要 Inno Setup 6.3 及以上；
; choco 和 GitHub 的 windows-latest 镜像里的版本都满足。
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0

OutputDir={#OutDir}
OutputBaseFilename=Runtoy-{#AppVersion}-x64-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern

UninstallDisplayName={#AppName} {#AppVersion}
UninstallDisplayIcon={app}\{#ExeName}
CloseApplications=yes
RestartApplications=no

; 语言只装英文（Inno 官方安装包自带）。想加简体中文需要先放一份
; ChineseSimplified.isl 到 Inno Setup 的 Languages 目录，然后取消下面注释：
;   Name: "chinesesimplified"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
; recursesubdirs/createallsubdirs 让 stage 目录里的资源子目录一起装进去。
; 少一个文件会在编译期直接失败，不会静默漏装。
Source: "{#StageDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#ExeName}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#ExeName}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#ExeName}"; Description: "{cm:LaunchProgram,{#StringChange(AppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; 只清理安装器自己可能产生的日志/缓存，不碰 %APPDATA%\Runtoy（用户配置要留着）。
Type: filesandordirs; Name: "{app}\logs"
