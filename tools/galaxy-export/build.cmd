@echo off
rem Builds SkipperGalaxyExport.exe with the C# compiler that comes with Windows (.NET
rem Framework 4.x). Run it on a computer with the AVEVA System Platform IDE installed.
setlocal
set CSC=%WINDIR%\Microsoft.NET\Framework\v4.0.30319\csc.exe
if "%GRACCESS%"=="" set GRACCESS=%CommonProgramFiles(x86)%\ArchestrA\ArchestrA.GRAccess.dll
if not exist "%GRACCESS%" set GRACCESS=%CommonProgramFiles%\ArchestrA\ArchestrA.GRAccess.dll
if not exist "%CSC%" (
  echo The .NET Framework 4 compiler was not found: %CSC%
  exit /b 1
)
if not exist "%GRACCESS%" (
  echo ArchestrA.GRAccess.dll was not found. Is the AVEVA System Platform IDE installed here?
  echo Set GRACCESS to its full path and run this again.
  exit /b 1
)
"%CSC%" /nologo /optimize+ /platform:x86 /target:exe /out:"%~dp0SkipperGalaxyExport.exe" /reference:"%GRACCESS%" "%~dp0GalaxyExport.cs"
if errorlevel 1 exit /b 1
echo Built %~dp0SkipperGalaxyExport.exe
