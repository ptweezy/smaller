@echo off
rem capi.bat ARCH - does the same as capi.sh with Visual Studio's compiler, for x64 or arm64: two C programs with the static
rem library, for both kinds of C runtime, and one with the DLL. A warning from the linker is an error.
setlocal
cd /d "%~dp0.."
for /f "usebackq tokens=*" %%i in (`"%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -property installationPath`) do set "vs=%%i"
call "%vs%\VC\Auxiliary\Build\vcvarsall.bat" %1 >nul || exit /b 1
set "options=/nologo /W3 /O2 /Icapi\include /Fo:target\ /Fe:target\capi-test.exe"
for %%b in (debug release) do (
	if %%b == debug (cargo build -q -p zmash-capi || exit /b 1) else (cargo build -q --release -p zmash-capi || exit /b 1)
	for %%r in (MD MT) do for %%t in (capi portable) do (
		cl %options% /%%r tests\%%t.c target\%%b\zmash.lib /link /WX || exit /b 1
		target\capi-test.exe || exit /b 1
	)
	cl %options% /MD tests\capi.c target\%%b\zmash.dll.lib || exit /b 1
	copy /y target\%%b\zmash.dll target\ >nul || exit /b 1
	target\capi-test.exe || exit /b 1
)
