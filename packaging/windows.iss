[Setup]
AppName=HomeDrop
AppVersion=0.2.0
DefaultDirName={localappdata}\Programs\HomeDrop
PrivilegesRequired=lowest
OutputDir=..\dist
OutputBaseFilename=HomeDrop-Windows-x64
UninstallDisplayIcon={app}\HomeDrop.exe
[Files]
Source: "..\target\release\home-file-transfer.exe"; DestDir: "{app}"; DestName: "HomeDrop.exe"; Flags: ignoreversion
[Icons]
Name: "{userprograms}\HomeDrop"; Filename: "{app}\HomeDrop.exe"
