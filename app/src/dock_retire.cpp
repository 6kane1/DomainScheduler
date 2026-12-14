// Domain Dock was part of some test builds (2.1.0, 05.12 - 09.12.2026) and is not part of Toolbox. Where one of them set
// it up, it is taken off once, outside a game: closed with its own --restore (the Windows taskbar and Start come back as
// they were), its autostart value and logon task removed, the remapping of the Windows keys to F24 put back to what the
// PC had, DomainDock.exe deleted. The dock's settings in %APPDATA%\Domain OS\Dock stay. Windows reads the key map at
// start-up, so the Windows keys work again after the next restart.
#include <windows.h>
#include <tlhelp32.h>

#include <string>
#include <vector>

#include "app.h"
#include "core.h"
#include "dos_core.h"

namespace {
const wchar_t* kRun = L"Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const wchar_t* kKbKey = L"SYSTEM\\CurrentControlSet\\Control\\Keyboard Layout";
const wchar_t* kBackupKey = L"SOFTWARE\\Domain OS\\Toolbox";
const wchar_t* kTaskKey = L"SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Schedule\\TaskCache\\Tree\\Domain OS\\Domain Dock";

std::wstring DockExe()
{
	wchar_t p[MAX_PATH];
	ExpandEnvironmentStringsW(L"%ProgramFiles%\\Domain OS\\DomainDock.exe", p, MAX_PATH);
	return p;
}
bool DockRuns() { return FindWindowW(L"DomainDockMain", nullptr) != nullptr; }

void RunHidden(std::wstring cmd, DWORD waitMs)
{
	STARTUPINFOW si{sizeof(si)};
	PROCESS_INFORMATION pi{};
	if (!CreateProcessW(nullptr, cmd.data(), nullptr, nullptr, FALSE, CREATE_NO_WINDOW, nullptr, nullptr, &si, &pi)) return;
	WaitForSingleObject(pi.hProcess, waitMs);
	CloseHandle(pi.hThread);
	CloseHandle(pi.hProcess);
}

// ---- the key map (Scancode Map): 8 bytes of zeros, the count with the terminator, entries new | old << 16, a zero
constexpr DWORD kLWin = 0xE05B, kRWin = 0xE05C, kF24 = 0x0076;
bool Ours(DWORD x) { return x == (kF24 | (kLWin << 16)) || x == (kF24 | (kRWin << 16)); }

std::vector<DWORD> KeyMap()
{
	std::vector<DWORD> e;
	DWORD n = 0;
	if (RegGetValueW(HKEY_LOCAL_MACHINE, kKbKey, L"Scancode Map", RRF_RT_REG_BINARY, nullptr, nullptr, &n) != ERROR_SUCCESS || n < 16) return e;
	std::vector<DWORD> v((n + 3) / 4);
	if (RegGetValueW(HKEY_LOCAL_MACHINE, kKbKey, L"Scancode Map", RRF_RT_REG_BINARY, nullptr, v.data(), &n) != ERROR_SUCCESS) return e;
	for (DWORD i = 0; i + 1 < v[2] && 3 + i < v.size(); ++i) e.push_back(v[3 + i]);
	return e;
}

bool KeysRemapped()
{
	int n = 0;
	for (DWORD x : KeyMap()) n += Ours(x);
	return n == 2;
}

/// The value from before the dock exactly (or none), else only our two entries out.
bool KeysBack()
{
	HKEY kb, bk;
	if (RegOpenKeyExW(HKEY_LOCAL_MACHINE, kKbKey, 0, KEY_READ | KEY_WRITE | KEY_WOW64_64KEY, &kb) != ERROR_SUCCESS) return false;
	if (RegCreateKeyExW(HKEY_LOCAL_MACHINE, kBackupKey, 0, nullptr, 0, KEY_READ | KEY_WRITE | KEY_WOW64_64KEY, nullptr, &bk, nullptr) != ERROR_SUCCESS)
	{
		RegCloseKey(kb);
		return false;
	}
	bool ok;
	DWORD t = 0, n = 0;
	if (RegQueryValueExW(bk, L"ScancodeMapBefore", nullptr, &t, nullptr, &n) == ERROR_SUCCESS)
	{
		std::vector<BYTE> old(n);
		RegQueryValueExW(bk, L"ScancodeMapBefore", nullptr, &t, old.data(), &n);
		// a number instead of a map: the PC had none
		ok = (t == REG_BINARY ? RegSetValueExW(kb, L"Scancode Map", 0, REG_BINARY, old.data(), n) : RegDeleteValueW(kb, L"Scancode Map")) == ERROR_SUCCESS;
		if (ok) RegDeleteValueW(bk, L"ScancodeMapBefore");
	}
	else
	{
		std::vector<DWORD> v{0, 0, 0};
		for (DWORD x : KeyMap())
			if (!Ours(x)) v.push_back(x);
		v.push_back(0);
		v[2] = (DWORD)v.size() - 3;
		ok = (v[2] == 1 ? RegDeleteValueW(kb, L"Scancode Map") : RegSetValueExW(kb, L"Scancode Map", 0, REG_BINARY, (const BYTE*)v.data(), (DWORD)(v.size() * 4))) == ERROR_SUCCESS;
	}
	RegCloseKey(bk);
	RegCloseKey(kb);
	return ok;
}

void KillDocks()
{
	HANDLE snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
	if (snap == INVALID_HANDLE_VALUE) return;
	PROCESSENTRY32W e{sizeof e};
	for (BOOL ok = Process32FirstW(snap, &e); ok; ok = Process32NextW(snap, &e))
		if (!_wcsicmp(e.szExeFile, L"DomainDock.exe"))
			if (HANDLE h = OpenProcess(PROCESS_TERMINATE | SYNCHRONIZE, FALSE, e.th32ProcessID)) { TerminateProcess(h, 0); WaitForSingleObject(h, 3000); CloseHandle(h); }
	CloseHandle(snap);
}

bool GameRuns() { return core::TakeJson(dos_shell_state())["game_running"].Bool(); }

DWORD WINAPI Retire(void*)
{
	bool runVal = RegGetValueW(HKEY_CURRENT_USER, kRun, L"Domain Dock", RRF_RT_ANY, nullptr, nullptr, nullptr) == ERROR_SUCCESS;
	// the task is looked up in the registry: this runs at every start, and schtasks.exe would be a process each time
	HKEY k;
	bool task = RegOpenKeyExW(HKEY_LOCAL_MACHINE, kTaskKey, 0, KEY_READ | KEY_WOW64_64KEY, &k) == ERROR_SUCCESS;
	if (task) RegCloseKey(k);
	std::wstring exe = DockExe();
	bool installed = GetFileAttributesW(exe.c_str()) != INVALID_FILE_ATTRIBUTES, remap = KeysRemapped();
	if (!runVal && !DockRuns() && !task && !installed && !remap) return 0;   // nothing of the dock on this PC
	for (int i = 0; i < 120 && GameRuns(); ++i) Sleep(30000);   // never during a game
	if (GameRuns())
	{
		core::Log("Domain Dock: removal postponed, a game is running");
		return 0;
	}
	if (installed && DockRuns())
	{
		RunHidden(L"\"" + exe + L"\" --restore", 6000);   // the dock ends itself and puts the Windows taskbar back
		for (int i = 0; i < 50 && DockRuns(); ++i) Sleep(100);
	}
	KillDocks();   // its guard (or a dock that did not answer): the guard puts the taskbar back as it ends
	if (runVal) RegDeleteKeyValueW(HKEY_CURRENT_USER, kRun, L"Domain Dock");
	if (task) RunHidden(L"schtasks.exe /Delete /TN \"\\Domain OS\\Domain Dock\" /F", 15000);
	std::string keys;
	if (remap)
	{
		bool ok = KeysBack();
		keys = ok ? " The Windows keys come back after the next restart." : " The Windows-key remapping could not be put back.";
		if (ok) app::TrayInfo(L::T("Domain Dock is removed. The Windows keys come back after the next restart."));
	}
	if (installed && !DeleteFileW(exe.c_str()) && GetFileAttributesW(exe.c_str()) != INVALID_FILE_ATTRIBUTES) MoveFileExW(exe.c_str(), nullptr, MOVEFILE_DELAY_UNTIL_REBOOT);
	DeleteFileW((exe + L".old").c_str());
	DeleteFileW((exe + L".new").c_str());
	core::Log("Domain Dock removed: the Windows taskbar and Start are back, its autostart and logon task are gone." + keys, core::Sev::Info);
	return 0;
}
} // namespace

void DockRetire()
{
	if (HANDLE t = CreateThread(nullptr, 0, Retire, nullptr, 0, nullptr)) CloseHandle(t);
}
